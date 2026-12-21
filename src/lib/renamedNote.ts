import {
  acquireAutosavePathChange,
  beginAutosavePathChange,
  commitAutosavePathChange,
} from '@/lib/autosaveFlush';
import { readdressNoteBaseline } from '@/lib/fileSystem';
import { readdressLeaveSave } from '@/lib/leaveSave';
import {
  useForgeStore,
  useNoteColorsStore,
  useNoteSelectionStore,
  useNoteStore,
  useQuickSwitcherStore,
  useSidebarOrderStore,
  useToastStore,
} from '@/stores';
import { useWordPressStore } from '@/stores/wordpressStore';

/**
 * Point every reference the app keeps to a note at its new path: open tabs,
 * a held leave-save, its color, selection, pin, sidebar place and WordPress
 * mapping. Used for renames made here and for ones followed from elsewhere.
 */
export function readdressRenamedNote(oldPath: string, newPath: string, newTitle: string): void {
  useNoteStore.getState().renameNoteReferences(oldPath, newPath, newTitle);
  readdressLeaveSave(oldPath, newPath, newTitle);
  useNoteColorsStore.getState().renameColor(oldPath, newPath);
  useNoteSelectionStore.getState().rename(oldPath, newPath);
  useQuickSwitcherStore.getState().renamePinnedNote(oldPath, newPath);
  useSidebarOrderStore.getState().renameNote(oldPath, newPath);
  useWordPressStore.getState().notePathChanged(oldPath, newPath);
}

/**
 * Move an open tab to the path its note was renamed to elsewhere, the way a
 * rename made here does, without touching disk: an edit still owed goes to the
 * new file, never the old. `serialize` is off only when the autosave itself
 * found the rename, since it may be running inside a structural change.
 */
export async function followRenamedNote(
  oldPath: string,
  newPath: string,
  serialize = true
): Promise<boolean> {
  const release = serialize ? await acquireAutosavePathChange() : () => {};
  try {
    if (!useNoteStore.getState().openTabs.some((tab) => tab.id === oldPath)) return false;
    const newTitle = (newPath.split('/').pop() ?? newPath).replace(/\.md$/, '');
    beginAutosavePathChange(oldPath);
    readdressNoteBaseline(oldPath.slice('notes/'.length), newPath.slice('notes/'.length));
    readdressRenamedNote(oldPath, newPath, newTitle);
    await commitAutosavePathChange(oldPath, newPath).catch((error) => {
      console.error('[renamedNote] Failed to save an edit under the new name:', error);
    });
    const synced = useForgeStore
      .getState()
      .forges.some((forge) => forge.isActive && forge.isSynced);
    useToastStore
      .getState()
      .addToast(
        'success',
        synced
          ? `Renamed to “${newTitle}” on another device`
          : `Renamed to “${newTitle}” outside Moldavite`
      );
    return true;
  } finally {
    release();
  }
}
