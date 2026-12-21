import { useState } from 'react';
import { useToast } from '@/hooks/useToast';
import {
  htmlToMarkdown,
  listNotes,
  markdownToHtml,
  noteContentToEditorHtml,
  preserveBufferCopy,
  readNoteWithMeta,
  swapConflictCopy,
  takeConflictCopy,
} from '@/lib/fileSystem';
import { flushPendingAutosave, resetAutosaveBaseline } from '@/lib/autosaveFlush';
import { useNoteStore } from '@/stores/noteStore';
import { ConfirmDialog } from '@/components/ui';
import { isLooseNote } from '@/lib/looseId';
import { noteBackendAddress } from '@/lib/cloudNotes';

export function ExternalChangeBanner() {
  const currentNote = useNoteStore((state) => state.currentNote);
  const externallyChanged = useNoteStore((state) => state.externallyChanged);
  const [isResolving, setIsResolving] = useState(false);
  const toast = useToast();

  if (!currentNote || isLooseNote(currentNote) || !externallyChanged.has(currentNote.id)) {
    return null;
  }

  const { filename } = noteBackendAddress(currentNote);
  const client = externallyChanged.get(currentNote.id);

  const keepBuffer = async () => {
    setIsResolving(true);
    await flushPendingAutosave();
    takeConflictCopy(filename, currentNote.isDaily, currentNote.isWeekly);
    useNoteStore.getState().clearExternallyChanged(currentNote.id);
    setIsResolving(false);
  };

  const handleUseDisk = async () => {
    setIsResolving(true);
    try {
      const mine = htmlToMarkdown(currentNote.content);
      let disk = await readNoteWithMeta(filename, currentNote.isDaily, currentNote.isWeekly);
      // An autosave that ran while this dialog was open already wrote the
      // buffer and kept the other version as a conflict copy. Swap the two,
      // so the note shows the disk version and the edit sits in that copy.
      const saved = htmlToMarkdown(markdownToHtml(disk.content)) === mine;
      const kept = takeConflictCopy(filename, currentNote.isDaily, currentNote.isWeekly);
      let copy: string | null = null;
      if (!saved) {
        copy = await preserveBufferCopy(filename, mine, currentNote.isDaily, currentNote.isWeekly);
      } else if (kept) {
        await swapConflictCopy(
          filename,
          kept,
          currentNote.isDaily,
          currentNote.isWeekly,
          disk.contentHash
        );
        copy = kept;
      }
      if (copy) disk = await readNoteWithMeta(filename, currentNote.isDaily, currentNote.isWeekly);
      const html = noteContentToEditorHtml(disk.content);
      useNoteStore.getState().applyExternalContent(currentNote.id, html);
      resetAutosaveBaseline(currentNote.id, html);
      listNotes()
        .then((notes) => useNoteStore.getState().setNotes(notes))
        .catch((error) => {
          console.error('[ExternalChangeBanner] Failed to refresh note list:', error);
        });
      if (copy) toast.success(`Saved your version as ${copy.split('/').pop() ?? copy}`);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      toast.error(`Could not use the disk version: ${message}`);
    } finally {
      setIsResolving(false);
    }
  };

  return (
    <ConfirmDialog
      title={client ? `${client} wants to change this note.` : 'This note changed on disk.'}
      message={
        client
          ? "You have unsaved edits. Accepting replaces them with the agent's version."
          : 'You have unsaved edits. Using the disk version replaces them.'
      }
      confirmLabel={client ? 'Accept' : 'Use disk version'}
      cancelLabel={client ? 'Keep mine' : 'Keep my version'}
      busy={isResolving}
      onConfirm={() => void handleUseDisk()}
      onCancel={() => void keepBuffer()}
    />
  );
}
