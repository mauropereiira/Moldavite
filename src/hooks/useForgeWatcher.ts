/**
 * Frontend reconciliation for external Forge filesystem events.
 * Event bursts coalesce into a note-list refresh. Open note bodies reconcile
 * independently: clean buffers reload, while dirty buffers remain untouched
 * and surface an explicit external-change decision. A body identical to the one
 * last read or written is ignored. When the file is gone, a clean tab closes and a
 * dirty one keeps its text, so leaving it saves the note back. A tab waiting for
 * iCloud is never treated as edited or missing: a change to its file loads the
 * downloaded body into it (see `lib/cloudNotes.ts`).
 *
 * A note renamed elsewhere reaches us as its file vanishing beside a new one in
 * the same batch (or, on a phone, a new one in the list on return). When exactly
 * one new note holds the body we last read or wrote, the tab follows it, edits,
 * caret and scroll included; otherwise the missing-file handling above applies.
 */

import { useEffect, useRef } from 'react';
import { listen } from '@tauri-apps/api/event';
import {
  type AgentWriteInfo,
  type NoteReadResult,
  adoptNoteSnapshot,
  drainNoteWrites,
  getLastPersistedMarkdown,
  htmlToMarkdown,
  isPersistedNoteHash,
  listNotes,
  listFolders,
  markdownToHtml,
  noteContentToEditorHtml,
  readNoteSnapshot,
  findRenamedNote,
  reconcileForgeIndexes,
  takeAgentWrite,
} from '@/lib';
import { getPendingAutosaveNoteId, resetAutosaveBaseline } from '@/lib/autosaveFlush';
import {
  type CloudChangePayload,
  applyCloudChange,
  isFolderUnavailableError,
  isNotDownloadedError,
  loadDownloadedNote,
  requestCloudDownload,
} from '@/lib/cloudNotes';
import { isLooseNote } from '@/lib/looseId';
import { folderLocationOf, isFolderForgeId } from '@/lib/forgeReadiness';
import { getActiveForgeName } from '@/lib/forgeStorage';
import { isMobilePlatform } from '@/lib/platform';
import { followRenamedNote } from '@/lib/renamedNote';
import { isContentEmpty } from '@/lib/validation';
import {
  markNoteTagsStale,
  useFolderStore,
  useForgeStore,
  useNoteColorsStore,
  useNoteStore,
  useToastStore,
} from '@/stores';
import type { Note } from '@/types';

/**
 * Payload emitted by the backend `forge:changed` event.
 *
 * `kind` is "modified" for any add/change/remove (the debouncer collapses
 * them); the frontend should treat any event as "something changed under
 * the Forge — refresh the list."
 */
const FOLDER_RECHECK_MS = 3000;

let folderLossShown = false;

/**
 * The open folder Forge's folder went away. Say so once and offer to choose it
 * again; the open notes stay as they are, and nothing falls back elsewhere.
 */
function showFolderUnavailable(message: string): void {
  if (folderLossShown) return;
  folderLossShown = true;
  const location = folderLocationOf(getActiveForgeName());
  useToastStore.getState().addToast(
    'error',
    message,
    undefined,
    location
      ? [
          {
            label: 'Choose again',
            onClick: () =>
              void useForgeStore
                .getState()
                .pickFolderForge({ action: 'replace', location })
                .catch((err) => {
                  useToastStore.getState().addToast('error', String(err));
                }),
          },
        ]
      : undefined
  );
}

interface ForgeChangePayload {
  kind: 'modified';
  relPath: string;
  /** Shared by the changes of one watcher or iCloud batch. */
  batch?: number;
}

/** Paths that may be the open note under a new name, fetched only if it vanished. */
type RenameCandidates = () => string[] | Promise<string[]>;

interface NoteAddress {
  filename: string;
  isDaily: boolean;
  isWeekly: boolean;
  stem?: string;
}

function noteAddress(relPath: string): NoteAddress | null {
  const daily = relPath.match(/^daily\/([^/]+)\.md$/);
  if (daily) {
    return { filename: `${daily[1]}.md`, isDaily: true, isWeekly: false, stem: daily[1] };
  }
  const weekly = relPath.match(/^weekly\/([^/]+)\.md$/);
  if (weekly) {
    return { filename: `${weekly[1]}.md`, isDaily: false, isWeekly: true, stem: weekly[1] };
  }
  if (relPath.startsWith('notes/') && relPath.endsWith('.md')) {
    return {
      filename: relPath.slice('notes/'.length),
      isDaily: false,
      isWeekly: false,
    };
  }
  return null;
}

function matchingOpenTab(relPath: string, address: NoteAddress, tabs: Note[]): Note | undefined {
  const exact = tabs.find((tab) => tab.id === relPath);
  if (exact) return exact;
  if (address.isDaily) {
    return tabs.find((tab) => tab.isDaily && tab.date === address.stem);
  }
  if (address.isWeekly) {
    return tabs.find((tab) => tab.isWeekly && tab.week === address.stem);
  }
  return tabs.find((tab) => !tab.isDaily && !tab.isWeekly && tab.id === relPath);
}

/** Gone only when the backend found no file and the list doesn't hold it unlocked. */
async function noteFileIsMissing(relPath: string, incoming: NoteReadResult): Promise<boolean> {
  if (!incoming.missing) return false;
  const notes = await listNotes();
  // Locked on another device: the plain file is gone and only the lock remains.
  return !notes.some((note) => note.path === relPath && !note.isLocked);
}

function warnNoteMissing(tab: Note): void {
  const message = `${tab.title} was deleted or moved outside Moldavite`;
  const toasts = useToastStore.getState();
  if (toasts.toasts.some((toast) => toast.message === message)) return;
  toasts.addToast('warning', message);
}

function noteRelPath(tab: Note): string | null {
  if (/^(notes|daily|weekly)\//.test(tab.id)) return tab.id;
  if (tab.isDaily && tab.date) return `daily/${tab.date}.md`;
  if (tab.isWeekly && tab.week) return `weekly/${tab.week}.md`;
  return null;
}

function activeForgeIsSynced(): boolean {
  return useForgeStore.getState().forges.some((forge) => forge.isActive && forge.isSynced);
}

/** The one new standalone note holding exactly the body this tab last read or wrote. */
async function renamedTo(
  relPath: string,
  address: NoteAddress,
  candidates: RenameCandidates | undefined
): Promise<string | null> {
  if (!candidates || address.isDaily || address.isWeekly) return null;
  const open = new Set(useNoteStore.getState().openTabs.map((tab) => tab.id));
  const paths = [...new Set(await candidates())].filter(
    (path) =>
      path !== relPath && path.startsWith('notes/') && path.endsWith('.md') && !open.has(path)
  );
  const matches: string[] = [];
  for (const path of paths) {
    try {
      const incoming = await readNoteSnapshot(path.slice('notes/'.length), false, false);
      if (
        incoming.content !== '' &&
        isPersistedNoteHash(address.filename, false, false, incoming.contentHash)
      ) {
        matches.push(path);
      }
    } catch {
      // Unreadable or not downloaded: not a match we can prove.
    }
  }
  if (matches.length > 0) return matches.length === 1 ? matches[0] : null;
  // The new name can reach a later watcher batch than the old name's removal,
  // as when a save lands just before the rename; look for it on disk instead.
  const found = await findRenamedNote(address.filename).catch(() => null);
  return found && !open.has(`notes/${found}`) ? `notes/${found}` : null;
}

async function followIfRenamed(
  relPath: string,
  address: NoteAddress,
  candidates: RenameCandidates | undefined
): Promise<boolean> {
  const target = await renamedTo(relPath, address, candidates);
  return target !== null && (await followRenamedNote(relPath, target));
}

function attributedClient(info: AgentWriteInfo | null): string | undefined {
  const client = info?.client?.trim();
  return client || undefined;
}

export async function reconcileExternalNoteChange(
  relPath: string,
  renameCandidates?: RenameCandidates
): Promise<void> {
  const address = noteAddress(relPath);
  if (!address) return;

  const opened = matchingOpenTab(relPath, address, useNoteStore.getState().openTabs);
  // A note unlocked for viewing has no plain file to compare with.
  if (!opened || useNoteStore.getState().unlockedNotes.has(opened.id)) return;
  // A save of this note still in flight would otherwise read back as an
  // external change: the disk already has it, the baseline does not yet.
  await drainNoteWrites(address.filename, address.isDaily, address.isWeekly).catch(() => {});

  const state = useNoteStore.getState();
  const tab = matchingOpenTab(relPath, address, state.openTabs);
  if (!tab) return;
  if (tab.cloudPending) {
    await loadDownloadedNote(tab.id);
    return;
  }

  const lastPersisted = getLastPersistedMarkdown(
    address.filename,
    address.isDaily,
    address.isWeekly
  );
  // The buffer holds `markdownToHtml(disk)` after TipTap normalised it, so
  // `htmlToMarkdown(buffer)` is a round-tripped string. Comparing that against
  // the raw disk Markdown reports every note whose Markdown does not survive
  // the round trip — different bullet markers, emphasis delimiters, escaping —
  // as dirty forever, and an untouched note then gets a conflict prompt on
  // every external write. Put both sides through the same lossy pipeline so
  // only real edits diverge.
  const persistedNormalized =
    lastPersisted === undefined ? undefined : htmlToMarkdown(markdownToHtml(lastPersisted));
  const dirty =
    getPendingAutosaveNoteId() === tab.id ||
    persistedNormalized === undefined ||
    htmlToMarkdown(tab.content) !== persistedNormalized;
  if (dirty) {
    let client: string | undefined;
    try {
      // This read must not advance the save baseline. Keep mine relies on the
      // older hash to preserve this incoming disk version as a conflict copy.
      const incoming = await readNoteSnapshot(address.filename, address.isDaily, address.isWeekly);
      // Gone first: a missing note reads as the empty note's hash.
      const missing = await noteFileIsMissing(relPath, incoming);
      if (
        !missing &&
        isPersistedNoteHash(
          address.filename,
          address.isDaily,
          address.isWeekly,
          incoming.contentHash
        )
      ) {
        return;
      }
      if (missing) {
        if (await followIfRenamed(relPath, address, renameCandidates)) return;
        // Emptying a daily or weekly note deletes its file; that is no outside change.
        const live = matchingOpenTab(relPath, address, useNoteStore.getState().openTabs);
        if (live && !isContentEmpty(live.content)) warnNoteMissing(live);
        return;
      }
      client = attributedClient(await takeAgentWrite(relPath, incoming.contentHash));
      if (
        isPersistedNoteHash(
          address.filename,
          address.isDaily,
          address.isWeekly,
          incoming.contentHash
        ) ||
        !matchingOpenTab(relPath, address, useNoteStore.getState().openTabs)
      ) {
        return;
      }
    } catch (error) {
      if (isNotDownloadedError(error)) {
        await requestCloudDownload(tab);
        return;
      }
      // The save banner already says the folder is gone; Use disk version would offer nothing.
      if (isFolderUnavailableError(error)) return;
      // A disk read or marker failure still presents the generic safe choice.
    }
    useNoteStore.getState().markExternallyChanged(tab.id, client);
    return;
  }

  // Read without advancing the conflict base. The tab can become dirty while
  // IPC is in flight, in which case Keep mine still needs the older hash to
  // preserve this incoming disk version as a conflict copy.
  let result: NoteReadResult;
  try {
    result = await readNoteSnapshot(address.filename, address.isDaily, address.isWeekly);
  } catch (error) {
    if (!isNotDownloadedError(error)) throw error;
    await requestCloudDownload(tab);
    return;
  }
  // Gone first: a missing note reads as the empty note's hash.
  const missing = await noteFileIsMissing(relPath, result);
  if (
    !missing &&
    isPersistedNoteHash(address.filename, address.isDaily, address.isWeekly, result.contentHash)
  ) {
    return;
  }
  if (missing && (await followIfRenamed(relPath, address, renameCandidates))) return;
  const liveState = useNoteStore.getState();
  const liveTab = matchingOpenTab(relPath, address, liveState.openTabs);
  if (!liveTab) return;
  if (missing) {
    if (liveTab === tab && getPendingAutosaveNoteId() !== tab.id) {
      liveState.removeTabByPath(tab.id);
    } else {
      warnNoteMissing(liveTab);
    }
    return;
  }
  if (liveTab !== tab || getPendingAutosaveNoteId() === tab.id) {
    const client = attributedClient(await takeAgentWrite(relPath, result.contentHash));
    liveState.markExternallyChanged(tab.id, client);
    return;
  }

  adoptNoteSnapshot(address.filename, address.isDaily, address.isWeekly, result);
  const html = noteContentToEditorHtml(result.content);
  liveState.applyExternalContent(tab.id, html);
  resetAutosaveBaseline(tab.id, html);
  const client = attributedClient(await takeAgentWrite(relPath, result.contentHash));
  useToastStore
    .getState()
    .addToast(
      'success',
      client
        ? `${client} updated this note.`
        : activeForgeIsSynced()
          ? 'Updated from another device'
          : 'This note was updated on disk.'
    );
}

/**
 * Subscribes to backend `forge:changed` and `forges:changed` events. When
 * something on disk changes outside of Moldavite (Obsidian, an editor, a
 * script…), we reconcile the note list, Forge list, and any semantically
 * matching open tab.
 */
export function useForgeWatcher(): void {
  const setNotes = useNoteStore((s) => s.setNotes);
  const refreshTimer = useRef<number | null>(null);

  useEffect(() => {
    let unlistenForge: (() => void) | undefined;
    let unlistenForges: (() => void) | undefined;
    const cloudListeners: (() => void)[] = [];
    let cancelled = false;
    let notesRefreshPending = false;
    let forgesRefreshPending = false;
    const colorPaths = new Set<string>();
    let colorsRescanPending = false;
    // Recent batches: the notes listed when each began, and the paths it changed.
    const batches = new Map<number, { listed: Set<string>; paths: Set<string> }>();
    const batchCandidates = (batch: number | undefined, relPath: string) => {
      if (batch === undefined) return undefined;
      let entry = batches.get(batch);
      if (!entry) {
        const listed = new Set(useNoteStore.getState().notes.map((note) => note.path));
        entry = { listed, paths: new Set() };
        batches.set(batch, entry);
        for (const old of batches.keys()) {
          if (batches.size <= 16) break;
          batches.delete(old);
        }
      }
      entry.paths.add(relPath);
      const { listed, paths } = entry;
      return () => [...paths].filter((path) => !listed.has(path));
    };

    const scheduleRefresh = () => {
      // Coalesce bursts: a folder rename can fan out to many events.
      if (refreshTimer.current !== null) {
        clearTimeout(refreshTimer.current);
      }
      refreshTimer.current = window.setTimeout(() => {
        refreshTimer.current = null;
        const shouldRefreshNotes = notesRefreshPending;
        const shouldRefreshForges = forgesRefreshPending;
        notesRefreshPending = false;
        forgesRefreshPending = false;

        if (shouldRefreshNotes) {
          listFolders()
            .then((folders) => {
              if (!cancelled) useFolderStore.getState().setFolders(folders);
            })
            .catch((err) => console.error('[useForgeWatcher] Folder refresh failed:', err));
          listNotes()
            .then((notes) => {
              if (!cancelled) setNotes(notes);
            })
            .catch((err) => {
              console.error('[useForgeWatcher] refresh failed:', err);
            });
        }
        const colors = useNoteColorsStore.getState();
        if (colorsRescanPending) {
          void colors.loadColors();
        } else if (colorPaths.size > 0) {
          void colors.refreshColors([...colorPaths]);
        }
        colorsRescanPending = false;
        colorPaths.clear();
        if (shouldRefreshForges) {
          void useForgeStore
            .getState()
            .loadForges()
            .catch((err) => {
              console.error('[useForgeWatcher] Forge-list refresh failed:', err);
            });
        }
      }, 200);
    };

    const subscribe = async () => {
      try {
        const off = await listen<ForgeChangePayload>('forge:changed', (event) => {
          markNoteTagsStale(event.payload.relPath);
          const changed = event.payload.relPath;
          if (changed.endsWith('.md')) colorPaths.add(changed);
          else if (/^(notes|daily|weekly)(\/|$)/.test(changed) && !/\.[^/]+$/.test(changed)) {
            colorsRescanPending = true;
          }
          const candidates = batchCandidates(event.payload.batch, changed);
          void reconcileExternalNoteChange(changed, candidates).catch((err) => {
            console.error('[useForgeWatcher] note reconciliation failed:', err);
          });
          notesRefreshPending = true;
          scheduleRefresh();
        });
        if (cancelled) {
          off();
        } else {
          unlistenForge = off;
        }

        const offForges = await listen<ForgeChangePayload>('forges:changed', () => {
          forgesRefreshPending = true;
          scheduleRefresh();
        });
        if (cancelled) {
          offForges();
        } else {
          unlistenForges = offForges;
        }
        // The open folder Forge's folder went away. Say so and offer to choose it
        // again; the open notes stay as they are, and nothing falls back elsewhere.
        const offFolder = await listen<string>('folder:unavailable', (event) => {
          showFolderUnavailable(event.payload);
        });
        if (cancelled) offFolder();
        else cloudListeners.push(offFolder);
        const offReady = await listen('icloud:ready', () => {
          notesRefreshPending = true;
          forgesRefreshPending = true;
          scheduleRefresh();
        });
        if (cancelled) offReady();
        else cloudListeners.push(offReady);
        // Emitted only for real changes: a name added or removed, a download
        // finishing or failing. Upload progress never reaches here.
        const offCloud = await listen<CloudChangePayload>('icloud:changed', (event) => {
          if (event.payload.refreshList) {
            notesRefreshPending = true;
            scheduleRefresh();
          }
          void applyCloudChange(event.payload);
        });
        if (cancelled) offCloud();
        else cloudListeners.push(offCloud);
      } catch (err) {
        console.error('[useForgeWatcher] subscribe failed:', err);
      }
    };

    void subscribe();

    folderLossShown = false;
    let lastRecheck = 0;
    // A slow provider can take longer than the timer; never stack re-reads.
    const rechecking = new Set<string>();
    // `catchUp` re-reads the note list and the indexes, which stats every
    // note; the folder Forge's timer only rechecks the open note.
    const recheck = (catchUp: boolean) => {
      if (document.visibilityState === 'hidden') return;
      const now = Date.now();
      if (now - lastRecheck < 1000) return;
      // Phones have no file watcher; a synced Forge gets list changes from iCloud.
      let candidates: RenameCandidates | undefined;
      if (catchUp && isMobilePlatform() && !activeForgeIsSynced()) {
        lastRecheck = now;
        notesRefreshPending = true;
        scheduleRefresh();
        const listed = new Set(useNoteStore.getState().notes.map((note) => note.path));
        let added: Promise<string[]> | undefined;
        candidates = () =>
          (added ??= listNotes().then((fresh) =>
            fresh.map((note) => note.path).filter((path) => !listed.has(path))
          ));
        void reconcileForgeIndexes()
          .then((report) => {
            const changes = report as { reindexed?: number; removed?: number } | null;
            if (cancelled || !changes || !(changes.reindexed || changes.removed)) return;
            // Re-read the list so backlinks panels ask the caught-up index again.
            notesRefreshPending = true;
            scheduleRefresh();
          })
          .catch((err) => console.error('[useForgeWatcher] index reconcile failed:', err));
      }
      const state = useNoteStore.getState();
      const tab = state.currentNote;
      if (!tab || isLooseNote(tab) || state.unlockedNotes.has(tab.id)) return;
      const relPath = noteRelPath(tab);
      if (!relPath || rechecking.has(relPath)) return;
      lastRecheck = now;
      rechecking.add(relPath);
      void reconcileExternalNoteChange(relPath, candidates)
        .then(() => {
          folderLossShown = false;
        })
        .catch((err) => {
          if (cancelled) return;
          if (isFolderUnavailableError(err)) {
            showFolderUnavailable(err instanceof Error ? err.message : String(err));
          } else console.error('[useForgeWatcher] note recheck failed:', err);
        })
        .finally(() => rechecking.delete(relPath));
    };
    const recheckActiveNote = () => recheck(true);
    document.addEventListener('visibilitychange', recheckActiveNote);
    window.addEventListener('focus', recheckActiveNote);
    // A host, a network share or another app can write into a picked folder
    // without coordinating, so its presenter never hears it. Follows the
    // backend-confirmed selection, which on a first session arrives after mount.
    let folderRecheck: number | null = null;
    const followActiveForge = (active: string | null) => {
      if (isFolderForgeId(active)) {
        folderRecheck ??= window.setInterval(() => recheck(false), FOLDER_RECHECK_MS);
      } else if (folderRecheck !== null) {
        window.clearInterval(folderRecheck);
        folderRecheck = null;
      }
    };
    followActiveForge(useForgeStore.getState().active);
    const unfollowActiveForge = useForgeStore.subscribe((state) => followActiveForge(state.active));
    // On a phone nothing else may load the list until the sidebar opens.
    if (useForgeStore.getState().active === null) {
      useForgeStore
        .getState()
        .loadForges()
        .catch((err) => console.error('[useForgeWatcher] Forge-list load failed:', err));
    }

    return () => {
      cancelled = true;
      unfollowActiveForge();
      if (folderRecheck !== null) window.clearInterval(folderRecheck);
      document.removeEventListener('visibilitychange', recheckActiveNote);
      window.removeEventListener('focus', recheckActiveNote);
      if (refreshTimer.current !== null) {
        clearTimeout(refreshTimer.current);
        refreshTimer.current = null;
      }
      if (unlistenForge) unlistenForge();
      if (unlistenForges) unlistenForges();
      for (const offCloud of cloudListeners) offCloud();
    };
  }, [setNotes]);
}
