/**
 * Notes in the synced Forge whose contents iCloud has not downloaded yet.
 *
 * Such a note opens as a placeholder tab (`Note.cloudPending`). Its empty body is not
 * the note's text, so nothing may write it: the note store ignores edits to it,
 * `writeNote` refuses its address until a read of the downloaded file is adopted, and
 * autosave and save-on-leave skip it. Downloading is explicit. When iCloud reports the
 * file on this device, `loadDownloadedNote` puts the real body in the tab, which then
 * behaves like any other note.
 */

import { create } from 'zustand';
import { safeInvoke as invoke } from './ipc';
import {
  adoptNoteSnapshot,
  filenameToNote,
  listNotes,
  noteContentToEditorHtml,
  readNoteSnapshot,
  registerCloudPlaceholderProbe,
} from './fileSystem';
import { resetAutosaveBaseline } from './autosaveFlush';
// Concrete store module, not the '@/stores' index, to avoid a module cycle.
import { useNoteStore } from '@/stores/noteStore';
import type { Note, NoteFile } from '@/types';
import { isFolderForgeId } from './forgeReadiness';
import { getActiveForgeName } from './forgeStorage';

/** Must match `NOT_DOWNLOADED` in `src-tauri/src/cloud_forge.rs` and the Swift `pendingDownload` text. */
export const NOT_DOWNLOADED_MESSAGE =
  "This note is in iCloud and hasn't downloaded to this device yet.";

/** Must match `FolderError.pendingDownload` in the Swift core: a picked folder's provider. */
export const FOLDER_NOT_DOWNLOADED_MESSAGE = "This note hasn't downloaded to this device yet.";

const OFFLINE_MESSAGE = "You're offline. Connect to the internet to download this note.";

/** Where a not-downloaded note is, in words: iCloud, or a picked folder's provider. */
export function inFolderForge(): boolean {
  return isFolderForgeId(getActiveForgeName());
}

export function notDownloadedLabel(): string {
  return inFolderForge() ? 'Not downloaded to this device' : 'In iCloud, not downloaded';
}

/** In `unavailable()` in `src-tauri/src/folder_forges.rs` and `FolderError.unavailable` in Swift. */
const FOLDER_UNAVAILABLE_MARK = 'It may have been moved, renamed or deleted';

/** A folder Forge's folder is gone or its access was lost: nothing about the note changed. */
export function isFolderUnavailableError(error: unknown): boolean {
  const message = error instanceof Error ? error.message : String(error);
  return message.includes(FOLDER_UNAVAILABLE_MARK);
}

export function isNotDownloadedError(error: unknown): boolean {
  const message = error instanceof Error ? error.message : String(error);
  return (
    message.includes(NOT_DOWNLOADED_MESSAGE) || message.includes(FOLDER_NOT_DOWNLOADED_MESSAGE)
  );
}

type DownloadStatus = { state: 'downloading' } | { state: 'error'; message: string };

interface CloudDownloadState {
  downloads: Record<string, DownloadStatus>;
  set: (noteId: string, status: DownloadStatus | null) => void;
}

export const useCloudDownloadStore = create<CloudDownloadState>((set) => ({
  downloads: {},
  set: (noteId, status) =>
    set((state) => {
      const downloads = { ...state.downloads };
      if (status) downloads[noteId] = status;
      else delete downloads[noteId];
      return { downloads };
    }),
}));

/** One iCloud item whose download state changed, as `icloud:changed` reports it. */
export interface CloudItemUpdate {
  path: string;
  downloaded: boolean;
  error: string | null;
}

export interface CloudChangePayload {
  refreshList: boolean;
  initial: boolean;
  items: CloudItemUpdate[];
}

export interface NoteAddress {
  filename: string;
  isDaily: boolean;
  isWeekly: boolean;
}

/**
 * The backend address of a Forge note, from its path id. A daily or weekly copy
 * such as `daily/2026-09-27 (copy).md` has no calendar date to rebuild it from.
 */
export function noteBackendAddress(note: Note): NoteAddress {
  const category = /^(daily|weekly|notes)\//.exec(note.id);
  const filename = category
    ? note.id.slice(category[0].length)
    : note.isDaily && note.date
      ? `${note.date}.md`
      : note.isWeekly && note.week
        ? `${note.week}.md`
        : `${note.title}.md`;
  return { filename, isDaily: note.isDaily, isWeekly: note.isWeekly };
}

function placeholderTab(noteId: string): Note | undefined {
  return useNoteStore.getState().openTabs.find((tab) => tab.id === noteId && tab.cloudPending);
}

registerCloudPlaceholderProbe((filename, isDaily, isWeekly) =>
  useNoteStore.getState().openTabs.some((tab) => {
    if (!tab.cloudPending || tab.isDaily !== isDaily || tab.isWeekly !== isWeekly) return false;
    return noteBackendAddress(tab).filename === filename;
  })
);

/** Whether the open tab for `noteId` is an iCloud placeholder right now. */
export function isOpenCloudPlaceholder(noteId: string): boolean {
  return placeholderTab(noteId) !== undefined;
}

/**
 * Open `noteFile` as a placeholder tab instead of reading it. The note list can
 * trail a download that already finished, so it then loads straight away; a read
 * of a note that is still remote asks iCloud for nothing.
 */
export function openCloudPlaceholder(noteFile: NoteFile, inNewTab: boolean): void {
  useNoteStore
    .getState()
    .openTab({ ...filenameToNote(noteFile, ''), cloudPending: true }, inNewTab);
  void loadDownloadedNote(noteFile.path).catch((error) =>
    console.error('[cloudNotes] Failed to load a downloaded note:', error)
  );
}

/**
 * Put the downloaded body into a placeholder tab. Resolves to false while the file is
 * still remote. A note that disappeared from the Forge closes its placeholder.
 */
export async function loadDownloadedNote(noteId: string): Promise<boolean> {
  const tab = placeholderTab(noteId);
  if (!tab) return false;
  const address = noteBackendAddress(tab);
  let result;
  try {
    result = await readNoteSnapshot(address.filename, address.isDaily, address.isWeekly);
  } catch (error) {
    if (isNotDownloadedError(error)) return false;
    throw error;
  }
  if (!placeholderTab(noteId)) return false;
  if (result.content === '') {
    // Closed only when the backend found no file and the list agrees; an empty
    // read alone is an empty note, and a list can be incomplete.
    const listed = (await listNotes()).find((note) => note.path === noteId);
    if (!placeholderTab(noteId)) return false;
    if (result.missing && !listed) {
      useCloudDownloadStore.getState().set(noteId, null);
      useNoteStore.getState().removeTabByPath(noteId);
      return false;
    }
    if (result.missing || listed?.notDownloaded) return false;
  }
  adoptNoteSnapshot(address.filename, address.isDaily, address.isWeekly, result);
  const html = noteContentToEditorHtml(result.content);
  useNoteStore.getState().applyExternalContent(noteId, html);
  resetAutosaveBaseline(noteId, html);
  useCloudDownloadStore.getState().set(noteId, null);
  return true;
}

/** Ask iCloud for a placeholder's contents; the tab loads them when they arrive. */
export async function downloadCloudNote(note: Note): Promise<void> {
  const downloads = useCloudDownloadStore.getState();
  if (typeof navigator !== 'undefined' && navigator.onLine === false) {
    downloads.set(note.id, { state: 'error', message: OFFLINE_MESSAGE });
    return;
  }
  downloads.set(note.id, { state: 'downloading' });
  try {
    const result = await invoke<{ downloaded: boolean; error: string | null }>(
      'icloud_download_note',
      { ...noteBackendAddress(note) }
    );
    if (result.error) {
      downloads.set(note.id, { state: 'error', message: result.error });
    } else if (result.downloaded) {
      await loadDownloadedNote(note.id);
    }
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    downloads.set(note.id, { state: 'error', message });
  }
}

/**
 * Ask iCloud for the newest version of an open note whose local copy is gone or
 * stale. Its tab keeps its text; the reload arrives as a watcher change.
 */
export async function requestCloudDownload(note: Note): Promise<void> {
  try {
    await invoke('icloud_download_note', { ...noteBackendAddress(note) });
  } catch (error) {
    console.error('[cloudNotes] Failed to request a download:', error);
  }
}

/**
 * Apply an `icloud:changed` event. Download status is kept for every note, open
 * or not, so a note left while downloading does not come back still spinning.
 */
export async function applyCloudChange(change: CloudChangePayload): Promise<void> {
  const downloads = useCloudDownloadStore.getState();
  for (const update of change.items) {
    if (update.downloaded) downloads.set(update.path, null);
    else if (update.error) downloads.set(update.path, { state: 'error', message: update.error });
  }
  const openTabs = useNoteStore.getState().openTabs;
  for (const update of change.items) {
    if (update.downloaded || update.error) continue;
    const tab = openTabs.find((open) => open.id === update.path && !open.cloudPending);
    if (tab) await requestCloudDownload(tab);
  }
  const placeholders = useNoteStore
    .getState()
    .openTabs.filter((tab) => tab.cloudPending)
    .map((tab) => tab.id);
  for (const noteId of placeholders) {
    const update = change.items.find((item) => item.path === noteId);
    if (update?.downloaded || change.initial) {
      await loadDownloadedNote(noteId).catch((error) =>
        console.error('[cloudNotes] Failed to load a downloaded note:', error)
      );
    }
  }
}
