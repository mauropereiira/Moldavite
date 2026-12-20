import { save } from '@tauri-apps/plugin-dialog';
import { isMobilePlatform, isTabletPlatform } from '@/lib/platform';
import {
  exportSingleNote,
  exportNoteToPdf,
  exportNoteAsPlaintext,
  readNoteSnapshot,
  noteFileBackendPath,
} from '@/lib';
import { useToast } from '@/hooks/useToast';
import {
  usePdfExportStore,
  useQuickSwitcherStore,
  useNoteSelectionStore,
  useSettingsStore,
} from '@/stores';
import type { NoteFile } from '@/types';
import { ContextMenuSurface } from './ContextMenuSurface';

interface NoteContextMenuProps {
  note: NoteFile;
  position: { x: number; y: number };
  onOpenInNewTab: (note: NoteFile) => void;
  onDuplicate: (note: NoteFile) => Promise<void>;
  onRename: (note: NoteFile) => void;
  onLock: (note: NoteFile) => void;
  onUnlock: (note: NoteFile) => void;
  onPermanentUnlock: (note: NoteFile) => void;
  onMoveToFolder: (note: NoteFile) => void;
  onDelete: (e: React.MouseEvent, note: NoteFile) => void;
  onClose: () => void;
}

const itemClass = 'shrink-0 w-full px-3 py-2 text-left text-sm transition-colors';

export function NoteContextMenu({
  note,
  position,
  onOpenInNewTab,
  onDuplicate,
  onRename,
  onLock,
  onUnlock,
  onPermanentUnlock,
  onMoveToFolder,
  onDelete,
  onClose,
}: NoteContextMenuProps) {
  const toast = useToast();
  const { togglePinned, isPinned } = useQuickSwitcherStore();
  const selected = useNoteSelectionStore((s) => s.selectedIds.has(note.path));
  // A new tab opens out of sight unless the tab bar is beside the Index: on
  // the desktop, and on an iPad wide enough that Layout pins the Index next to
  // the note. On a phone, or an iPad in a narrow Split View, the Index covers
  // the note and its tab bar.
  const tabsBesideIndex = useSettingsStore(
    (s) => !isMobilePlatform() || (isTabletPlatform() && s.indexMode === 'pinned')
  );

  const handleExportMarkdown = async () => {
    try {
      if (isMobilePlatform()) {
        const { exportMobileNote } = await import('@/lib/mobileNoteExport');
        if (await exportMobileNote(note.path, 'markdown')) toast.success('Note exported');
        onClose();
        return;
      }
      const defaultName = note.name.replace(/\.md$/, '');
      const destination = await save({
        title: 'Export Note',
        defaultPath: `${defaultName}.md`,
        filters: [{ name: 'Markdown', extensions: ['md'] }],
      });
      if (destination) {
        await exportSingleNote(
          noteFileBackendPath(note),
          destination,
          note.isDaily || false,
          note.isWeekly || false
        );
        toast.success('Note exported');
      }
    } catch (_error) {
      toast.error('Failed to export note');
    }
    onClose();
  };

  const handleExportPdf = async () => {
    try {
      const defaultName = note.name.replace(/\.md$/, '');
      const destination = await save({
        title: 'Export as PDF',
        defaultPath: `${defaultName}.pdf`,
        filters: [{ name: 'PDF', extensions: ['pdf'] }],
      });
      if (destination) {
        const { content } = await readNoteSnapshot(
          noteFileBackendPath(note),
          note.isDaily || false,
          note.isWeekly || false
        );
        // Use the last persisted PDF options. The editor's PDF menu offers a
        // full picker; the sidebar context menu stays one-click for speed and
        // simply respects the most recent choice.
        const { pageSize, margin } = usePdfExportStore.getState();
        await exportNoteToPdf(defaultName, content, destination, { pageSize, margin });
        toast.success('Note exported as PDF');
      }
    } catch (error) {
      console.error('[Sidebar] PDF export failed:', error);
      toast.error('Failed to export PDF');
    }
    onClose();
  };

  const handleExportPlaintext = async () => {
    try {
      if (isMobilePlatform()) {
        const { exportMobileNote } = await import('@/lib/mobileNoteExport');
        if (await exportMobileNote(note.path, 'plaintext')) toast.success('Exported as plain text');
        onClose();
        return;
      }
      const defaultName = note.name.replace(/\.md$/, '');
      const destination = await save({
        title: 'Export as plain text',
        defaultPath: `${defaultName}.txt`,
        filters: [{ name: 'Plain Text', extensions: ['txt'] }],
      });
      if (destination) {
        await exportNoteAsPlaintext(
          noteFileBackendPath(note),
          destination,
          note.isDaily || false,
          note.isWeekly || false
        );
        toast.success('Exported as plain text');
      }
    } catch (error) {
      console.error('[Sidebar] Plaintext export failed:', error);
      toast.error('Failed to export plaintext');
    }
    onClose();
  };

  const handleDuplicate = async () => {
    try {
      await onDuplicate(note);
      toast.success('Note duplicated');
    } catch (_error) {
      toast.error('Failed to duplicate note');
    }
    onClose();
  };

  return (
    <ContextMenuSurface position={position} onClose={onClose}>
      {isMobilePlatform() && (
        <button
          role="menuitem"
          className={itemClass}
          style={{ color: 'var(--text-primary)' }}
          onClick={() => {
            useNoteSelectionStore.getState().toggle(note.path);
            onClose();
          }}
        >
          {selected ? 'Deselect note' : 'Select note'}
        </button>
      )}
      {note.isLocked ? (
        <>
          <button
            onClick={() => onUnlock(note)}
            role="menuitem"
            className={itemClass}
            style={{ color: 'var(--text-primary)' }}
          >
            View note
          </button>
          <button
            onClick={() => onPermanentUnlock(note)}
            role="menuitem"
            className={itemClass}
            style={{ color: 'var(--text-primary)' }}
          >
            Remove lock
          </button>
        </>
      ) : (
        <button
          onClick={() => onLock(note)}
          role="menuitem"
          className={itemClass}
          style={{ color: 'var(--text-primary)' }}
        >
          Lock note
        </button>
      )}
      {/* Pinning is the one action here that is equally sensible for a locked
          note: it means "keep this to hand", not "show me what's inside". */}
      <button
        onClick={() => {
          togglePinned(note.path);
          onClose();
        }}
        role="menuitem"
        className={itemClass}
        style={{ color: 'var(--text-primary)' }}
      >
        {isPinned(note.path) ? 'Unpin from top bar' : 'Pin to top bar'}
      </button>
      {!note.isLocked && tabsBesideIndex && (
        <button
          onClick={() => {
            onOpenInNewTab(note);
            onClose();
          }}
          role="menuitem"
          className={itemClass}
          style={{ color: 'var(--text-primary)' }}
        >
          Open in new tab
        </button>
      )}
      {/* A copy would lose the date or week that autosave identifies these notes by. */}
      {!note.isLocked && !note.isDaily && !note.isWeekly && (
        <button
          onClick={handleDuplicate}
          role="menuitem"
          className={itemClass}
          style={{ color: 'var(--text-primary)' }}
        >
          Duplicate
        </button>
      )}
      {!note.isLocked && !note.isDaily && !note.isWeekly && (
        <button
          onClick={() => {
            onRename(note);
            onClose();
          }}
          role="menuitem"
          className={itemClass}
          style={{ color: 'var(--text-primary)' }}
        >
          Rename…
        </button>
      )}
      {!note.isLocked && (
        <button
          onClick={handleExportMarkdown}
          role="menuitem"
          className={itemClass}
          style={{ color: 'var(--text-primary)' }}
        >
          Export as Markdown
        </button>
      )}
      {!note.isLocked && !isMobilePlatform() && (
        <button
          onClick={handleExportPdf}
          role="menuitem"
          className={itemClass}
          style={{ color: 'var(--text-primary)' }}
        >
          Export as PDF
        </button>
      )}
      {!note.isLocked && (
        <button
          onClick={handleExportPlaintext}
          role="menuitem"
          className={itemClass}
          style={{ color: 'var(--text-primary)' }}
        >
          Export as plain text
        </button>
      )}
      {!note.isDaily && !note.isWeekly && !note.isLocked && (
        <button
          onClick={() => onMoveToFolder(note)}
          role="menuitem"
          className={itemClass}
          style={{ color: 'var(--text-primary)' }}
        >
          Move to folder…
        </button>
      )}
      <div
        role="separator"
        className="my-1 shrink-0"
        style={{ borderTop: '1px solid var(--border-muted)' }}
      />
      <button
        onClick={(e) => {
          onDelete(e, note);
          onClose();
        }}
        role="menuitem"
        className={itemClass}
        style={{ color: 'var(--error)' }}
      >
        Delete note
      </button>
    </ContextMenuSurface>
  );
}
