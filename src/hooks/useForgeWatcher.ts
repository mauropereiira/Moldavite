/**
 * Frontend reconciliation for external Forge filesystem events.
 * Event bursts coalesce into a note-list refresh. Open note bodies reconcile
 * independently: clean buffers reload, while dirty buffers remain untouched
 * and surface an explicit external-change decision. A body identical to the one
 * last read or written is ignored. When the file is gone, a clean tab closes and a
 * dirty one keeps its text, so leaving it saves the note back. A tab waiting for
 * iCloud is never treated as edited or missing: a change to its file loads the
 * downloaded body into it (see `lib/cloudNotes.ts`).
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
  takeAgentWrite,
} from '@/lib';
import { getPendingAutosaveNoteId, resetAutosaveBaseline } from '@/lib/autosaveFlush';
import {
  type CloudChangePayload,
  applyCloudChange,
  isNotDownloadedError,
  loadDownloadedNote,
  requestCloudDownload,
} from '@/lib/cloudNotes';
import { isLooseNote } from '@/lib/looseId';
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
interface ForgeChangePayload {
  kind: 'modified';
  relPath: string;
}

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

/** `read_note` answers a missing file with an empty body, so only the list can tell. */
async function noteFileIsMissing(relPath: string, incoming: NoteReadResult): Promise<boolean> {
  if (incoming.content !== '') return false;
  const notes = await listNotes();
  return !notes.some((note) => note.path === relPath);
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

function attributedClient(info: AgentWriteInfo | null): string | undefined {
  const client = info?.client?.trim();
  return client || undefined;
}

export async function reconcileExternalNoteChange(relPath: string): Promise<void> {
  const address = noteAddress(relPath);
  if (!address) return;

  if (!matchingOpenTab(relPath, address, useNoteStore.getState().openTabs)) return;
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
      if (
        isPersistedNoteHash(
          address.filename,
          address.isDaily,
          address.isWeekly,
          incoming.contentHash
        )
      ) {
        return;
      }
      if (await noteFileIsMissing(relPath, incoming)) {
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
  if (
    isPersistedNoteHash(address.filename, address.isDaily, address.isWeekly, result.contentHash)
  ) {
    return;
  }
  const missing = await noteFileIsMissing(relPath, result);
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
          void reconcileExternalNoteChange(event.payload.relPath).catch((err) => {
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

    let lastRecheck = 0;
    const recheckActiveNote = () => {
      if (document.visibilityState === 'hidden') return;
      const now = Date.now();
      if (now - lastRecheck < 1000) return;
      const state = useNoteStore.getState();
      const tab = state.currentNote;
      if (!tab || isLooseNote(tab) || state.unlockedNotes.has(tab.id)) return;
      const relPath = noteRelPath(tab);
      if (!relPath) return;
      lastRecheck = now;
      void reconcileExternalNoteChange(relPath).catch((err) => {
        console.error('[useForgeWatcher] note recheck failed:', err);
      });
    };
    document.addEventListener('visibilitychange', recheckActiveNote);
    window.addEventListener('focus', recheckActiveNote);

    return () => {
      cancelled = true;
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
