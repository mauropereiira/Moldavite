/**
 * Debounced persistence lifecycle for the active editable note.
 *
 * A note switch seeds the baseline and cancels the prior timer; content changes
 * replace one pending debounce; effect cleanup cancels stale callbacks. Navigation
 * performs its immediate flush in `lib/leaveSave.ts`, while lock transitions
 * reject new writes and drain in-flight writes in `lib/fileSystem.ts`. Temporarily
 * unlocked notes are view-only and must never be written back as plaintext, and a
 * tab still waiting for iCloud (`cloudPending`) has no text of its own to write.
 * A loose note (a file outside the Forge) is saved to its own file by session id
 * and never reaches the Forge addressing below.
 */

import { useCallback, useEffect, useRef } from 'react';
import { useNoteStore } from '@/stores/noteStore';
import { useTaskStatusStore } from '@/stores/taskStatusStore';
import { useSaveFailureStore } from '@/stores/saveFailureStore';
import {
  writeNote,
  deleteNote,
  htmlToMarkdown,
  isContentEmpty,
  parseTaskStatus,
  notifyConflictCopy,
  LockedNoteWriteError,
  MovedNoteWriteError,
} from '@/lib';
import {
  registerAutosaveBaselineReset,
  registerAutosaveFlush,
  registerAutosavePathChange,
  registerAutosavePendingProbe,
} from '@/lib/autosaveFlush';
import { discardLeaveSave, saveNoteOnLeave } from '@/lib/leaveSave';
import { isLooseNote, isLooseViewOnly } from '@/lib/looseId';
import { followRenamedNote } from '@/lib/renamedNote';
import { reportLooseSaveFailure, writeLooseNote } from '@/lib/looseFiles';
import type { Note, NoteFile } from '@/types';

type PendingAutosaveDiscard = (noteId: string, content: string) => void;
let pendingAutosaveDiscard: PendingAutosaveDiscard | null = null;

/** Explicit note deletion may discard an owed save only after disk writes have drained. */
export function discardPendingAutosaveForNote(noteId: string, content: string): void {
  pendingAutosaveDiscard?.(noteId, content);
}

/** How long after the last edit a note is written. Mutable only so tests can stretch it. */
export const autoSaveTiming = { delayMs: 300 };

/**
 * Automatically saves note changes after a short delay.
 * Handles daily note creation/deletion based on content and converts HTML to Markdown.
 * Debounces saves to prevent excessive disk writes while typing.
 */
export function useAutoSave() {
  const { currentNote, setIsSaving, setNotes } = useNoteStore();
  const getState = useNoteStore.getState;
  const timeoutRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const lastContentRef = useRef<string>('');
  const lastNoteIdRef = useRef<string | null>(null);
  /**
   * The note a debounced write is still owed to. Held separately from
   * `currentNote` so that switching notes can settle the previous one's edit
   * against the note it actually belongs to.
   */
  const pendingRef = useRef<Note | null>(null);
  const inFlightRef = useRef(new Set<{ note: Note }>());
  const heldPathChangeNoteRef = useRef<Note | null>(null);
  const leaveFlushesRef = useRef(new Set<Promise<unknown>>());
  const pathChangeRef = useRef<{ oldId: string; newId?: string } | null>(null);

  /**
   * Write one note to disk immediately. Takes the note explicitly rather than
   * closing over `currentNote`, so a flush triggered by a note switch persists
   * the note being left rather than the one being opened.
   */
  const persistNote = useCallback(
    async (note: Note) => {
      if (note.cloudPending) {
        if (pendingRef.current === note) pendingRef.current = null;
        return;
      }
      const settled = () => {
        if (pendingRef.current === note) pendingRef.current = null;
        const liveNote = getState().openTabs.find((tab) => tab.id === note.id);
        if (
          lastNoteIdRef.current === note.id &&
          liveNote?.content === note.content &&
          pendingRef.current?.id !== note.id
        ) {
          lastContentRef.current = note.content;
        }
        getState().markNoteSaved(note.id, note.content);
        discardLeaveSave(note.id);
      };
      const inFlight = { note };
      if (isLooseNote(note)) {
        if (isLooseViewOnly(note)) {
          if (pendingRef.current === note) pendingRef.current = null;
          return;
        }
        try {
          inFlightRef.current.add(inFlight);
          setIsSaving(true);
          await writeLooseNote(note);
          settled();
        } catch (error) {
          if (pendingRef.current === note) pendingRef.current = null;
          reportLooseSaveFailure(note, error);
        } finally {
          inFlightRef.current.delete(inFlight);
          setIsSaving(false);
        }
        return;
      }
      try {
        inFlightRef.current.add(inFlight);
        setIsSaving(true);

        let filename: string;
        if (note.isDaily && note.date) {
          filename = `${note.date}.md`;
        } else if (note.isWeekly && note.week) {
          filename = `${note.week}.md`;
        } else {
          // Address the note by its on-disk path (folder included); the display
          // title can diverge from the filename and must never decide where we save.
          filename = note.id.startsWith('notes/')
            ? note.id.slice('notes/'.length)
            : `${note.title}.md`;
        }

        const currentNote = note;
        const isEmpty = isContentEmpty(currentNote.content);
        const freshNotes = getState().notes;

        if (currentNote.isDaily) {
          const dateStr = currentNote.date;
          const existsInList = freshNotes.some((n) => n.path === currentNote.id);
          const { setTaskStatus, removeTaskStatus } = useTaskStatusStore.getState();

          if (isEmpty) {
            // Content is empty - delete the file if it exists
            if (existsInList) {
              try {
                await deleteNote(filename, true, false, { guarded: true });
                const updatedNotes = freshNotes.filter((n) => n.path !== currentNote.id);
                setNotes(updatedNotes);
                if (dateStr) removeTaskStatus(dateStr);
              } catch (deleteError) {
                console.error('[useAutoSave] Delete failed:', deleteError);
                throw deleteError;
              }
            } else if (dateStr) {
              removeTaskStatus(dateStr);
            }
          } else {
            // Content is not empty - save and add to list if needed
            const markdownContent = htmlToMarkdown(currentNote.content);
            notifyConflictCopy(await writeNote(filename, markdownContent, true, false));

            if (!existsInList) {
              const noteFile: NoteFile = {
                name: filename,
                path: `daily/${filename}`,
                isDaily: true,
                isWeekly: false,
                date: dateStr,
                isLocked: false,
              };
              setNotes([...freshNotes, noteFile]);
            }

            if (dateStr) {
              const taskStatus = parseTaskStatus(currentNote.content);
              setTaskStatus(dateStr, taskStatus);
            }
          }
        } else if (currentNote.isWeekly) {
          const weekStr = currentNote.week;
          const existsInList = freshNotes.some((n) => n.path === currentNote.id);

          if (isEmpty) {
            // Content is empty - delete the file if it exists
            if (existsInList) {
              try {
                await deleteNote(filename, false, true, { guarded: true });
                const updatedNotes = freshNotes.filter((n) => n.path !== currentNote.id);
                setNotes(updatedNotes);
              } catch (deleteError) {
                console.error('[useAutoSave] Delete weekly note failed:', deleteError);
                throw deleteError;
              }
            }
          } else {
            // Content is not empty - save and add to list if needed
            const markdownContent = htmlToMarkdown(currentNote.content);
            notifyConflictCopy(await writeNote(filename, markdownContent, false, true));

            if (!existsInList) {
              const noteFile: NoteFile = {
                name: filename,
                path: `weekly/${filename}`,
                isDaily: false,
                isWeekly: true,
                week: weekStr,
                isLocked: false,
              };
              setNotes([...freshNotes, noteFile]);
            }
          }
        } else {
          // Standalone note - just save normally
          const markdownContent = htmlToMarkdown(currentNote.content);
          notifyConflictCopy(await writeNote(filename, markdownContent, false, false));
        }

        settled();
      } catch (error) {
        if (error instanceof LockedNoteWriteError) {
          if (pendingRef.current === note) pendingRef.current = null;
          return;
        }
        if (error instanceof MovedNoteWriteError && note.id.startsWith('notes/')) {
          // Renamed elsewhere before this edit landed: take the edit, or a
          // newer one still owed, to the new name instead of recreating the old.
          const newId = `notes/${error.filename}`;
          if (pendingRef.current?.id !== note.id) heldPathChangeNoteRef.current = note;
          if (await followRenamedNote(note.id, newId, false)) return;
          // The tab closed before its last edit landed: save that edit there.
          if (heldPathChangeNoteRef.current === note) heldPathChangeNoteRef.current = null;
          if (pendingRef.current === note) pendingRef.current = null;
          await persistNote({ ...note, id: newId });
          return;
        }
        console.error('[useAutoSave] Auto-save failed:', error);
        const msg = error instanceof Error ? error.message : String(error);
        useSaveFailureStore.getState().markSaveFailed(note.id, msg);
        throw error;
      } finally {
        inFlightRef.current.delete(inFlight);
        setIsSaving(false);
      }
    },
    [setIsSaving, setNotes, getState]
  );

  /** Settle any owed write now, cancelling the debounce that would have done it. */
  const flushPending = useCallback(async () => {
    // A left note's failed write is handed to the leave-save hold only after it
    // settles; waiting for that lets a close or reload see the hold.
    const leaving = [...leaveFlushesRef.current];
    if (timeoutRef.current) {
      clearTimeout(timeoutRef.current);
      timeoutRef.current = null;
    }
    const held = heldPathChangeNoteRef.current;
    const transition = pathChangeRef.current;
    if (
      held &&
      held.id !== transition?.oldId &&
      (transition?.newId === undefined || held.id !== transition.newId)
    ) {
      await persistNote(held);
      if (heldPathChangeNoteRef.current === held) heldPathChangeNoteRef.current = null;
    }
    const pending = pendingRef.current;
    if (pending) await persistNote(pending);
    await Promise.all(leaving);
  }, [persistNote]);

  // Expose the flush so a Forge switch can await it before reloading the window.
  useEffect(() => registerAutosaveFlush(flushPending), [flushPending]);

  const pendingProbe = useCallback(
    () => heldPathChangeNoteRef.current?.id ?? pendingRef.current?.id ?? null,
    []
  );
  useEffect(() => registerAutosavePendingProbe(pendingProbe), [pendingProbe]);

  const queuePending = useCallback(
    (note: Note) => {
      if (timeoutRef.current !== null) clearTimeout(timeoutRef.current);
      pendingRef.current = note;
      timeoutRef.current = setTimeout(() => {
        timeoutRef.current = null;
        // The conflict dialog promises these edits are unsaved until the user
        // chooses; the write stays owed for Keep my version, leaving or closing.
        if (getState().externallyChanged.has(note.id)) return;
        void persistNote(note).catch(() => {});
      }, autoSaveTiming.delayMs);
    },
    [persistNote, getState]
  );

  const beginPathChange = useCallback((noteId: string) => {
    if (timeoutRef.current !== null) {
      clearTimeout(timeoutRef.current);
      timeoutRef.current = null;
    }
    // An edit still owed to the old address moves with the note; writing it
    // there would bring back the file that was just renamed away.
    if (pendingRef.current?.id === noteId) {
      heldPathChangeNoteRef.current = pendingRef.current;
      pendingRef.current = null;
    }
    pathChangeRef.current = { oldId: noteId };
  }, []);
  const commitPathChange = useCallback(
    async (oldId: string, newId: string) => {
      const transition = pathChangeRef.current;
      if (transition?.oldId !== oldId) return;
      transition.newId = newId;
      if (heldPathChangeNoteRef.current?.id === oldId) {
        heldPathChangeNoteRef.current = { ...heldPathChangeNoteRef.current, id: newId };
      }
      if (lastNoteIdRef.current === oldId) lastNoteIdRef.current = newId;
      try {
        while (heldPathChangeNoteRef.current?.id === newId) {
          const held = heldPathChangeNoteRef.current;
          await persistNote(held);
          if (heldPathChangeNoteRef.current === held) heldPathChangeNoteRef.current = null;
        }
      } catch (error) {
        const held = heldPathChangeNoteRef.current;
        if (held?.id === newId) {
          heldPathChangeNoteRef.current = null;
          queuePending(held);
        }
        throw error;
      } finally {
        if (pathChangeRef.current === transition) pathChangeRef.current = null;
      }
    },
    [persistNote, queuePending]
  );
  const abortPathChange = useCallback(
    async (noteId: string) => {
      const transition = pathChangeRef.current;
      if (transition?.oldId !== noteId) return;
      try {
        while (heldPathChangeNoteRef.current?.id === noteId) {
          const held = heldPathChangeNoteRef.current;
          await persistNote(held);
          if (heldPathChangeNoteRef.current === held) heldPathChangeNoteRef.current = null;
        }
      } catch (error) {
        const held = heldPathChangeNoteRef.current;
        if (held?.id === noteId) {
          heldPathChangeNoteRef.current = null;
          queuePending(held);
        }
        throw error;
      } finally {
        if (pathChangeRef.current === transition) pathChangeRef.current = null;
      }
    },
    [persistNote, queuePending]
  );
  useEffect(
    () =>
      registerAutosavePathChange({
        begin: beginPathChange,
        commit: commitPathChange,
        abort: abortPathChange,
      }),
    [abortPathChange, beginPathChange, commitPathChange]
  );

  const resetBaseline = useCallback((noteId: string, content: string, keepNewerEdits = false) => {
    if (keepNewerEdits) {
      const owed = heldPathChangeNoteRef.current ?? pendingRef.current;
      if (owed?.id === noteId && owed.content !== content) return;
    }
    if (heldPathChangeNoteRef.current?.id === noteId) {
      heldPathChangeNoteRef.current = null;
    }
    if (pendingRef.current?.id === noteId) {
      if (timeoutRef.current !== null) clearTimeout(timeoutRef.current);
      timeoutRef.current = null;
      pendingRef.current = null;
    }
    if (lastNoteIdRef.current === noteId) {
      lastContentRef.current = content;
    }
  }, []);
  useEffect(() => registerAutosaveBaselineReset(resetBaseline), [resetBaseline]);

  const discardPending = useCallback((noteId: string, content: string) => {
    const transition = pathChangeRef.current;
    if (transition?.oldId === noteId || transition?.newId === noteId) {
      pathChangeRef.current = null;
    }
    if (heldPathChangeNoteRef.current?.id === noteId) {
      heldPathChangeNoteRef.current = null;
    }
    if (pendingRef.current?.id === noteId) {
      if (timeoutRef.current !== null) clearTimeout(timeoutRef.current);
      timeoutRef.current = null;
      pendingRef.current = null;
    }
    if (lastNoteIdRef.current === noteId) {
      lastContentRef.current = content;
    }
  }, []);
  useEffect(() => {
    pendingAutosaveDiscard = discardPending;
    return () => {
      if (pendingAutosaveDiscard === discardPending) pendingAutosaveDiscard = null;
    };
  }, [discardPending]);

  /**
   * Settle the write owed to the note just left. Autosave only tries again on
   * the next edit, which is now in another note and replaces the owed one, so a
   * failure moves the edit to the leave-save hold, which retries it.
   */
  const flushLeftNote = useCallback(() => {
    const left = pendingRef.current;
    const settling = flushPending().catch(async () => {
      if (!left || getState().currentNote?.id === left.id) return;
      const owed = pendingRef.current;
      // Newer text for the same note is owed by autosave; typing in another
      // note only replaced the pending reference, so the failed edit is held.
      if (owed !== left && owed?.id === left.id) return;
      await saveNoteOnLeave(left, true);
    });
    leaveFlushesRef.current.add(settling);
    void settling.finally(() => leaveFlushesRef.current.delete(settling));
  }, [flushPending, getState]);

  useEffect(() => {
    if (!currentNote) {
      // Losing the active note must not drop an edit it was still owed.
      flushLeftNote();
      lastNoteIdRef.current = null;
      lastContentRef.current = '';
      return;
    }

    // Temporarily decrypted notes remain encrypted on disk and are view-only.
    if (getState().unlockedNotes.has(currentNote.id) || isLooseViewOnly(currentNote)) {
      return;
    }

    const isNewNote = currentNote.id !== lastNoteIdRef.current;

    if (isNewNote) {
      // Switching notes (tab click, Cmd+W, tab shortcuts) used to cancel the
      // previous note's debounce outright, losing the edit — and re-seeding the
      // baseline below meant switching back could not recover it either.
      flushLeftNote();
      lastNoteIdRef.current = currentNote.id;
      lastContentRef.current = currentNote.content;
      return;
    }

    if (currentNote.cloudPending) {
      lastContentRef.current = currentNote.content;
      return;
    }

    const pathChange = pathChangeRef.current;
    const movingNote = currentNote.id === pathChange?.oldId || currentNote.id === pathChange?.newId;
    // The re-addressed tab carrying the text already held for the move owes
    // nothing new; replacing the held note would save the same text twice.
    if (movingNote && heldPathChangeNoteRef.current?.content === currentNote.content) return;
    if (movingNote && currentNote.content !== lastContentRef.current) {
      heldPathChangeNoteRef.current = currentNote;
      return;
    }
    if (heldPathChangeNoteRef.current?.id === currentNote.id) {
      heldPathChangeNoteRef.current = currentNote;
      return;
    }

    // Undo still owes a write if different text is already on its way to disk.
    const differentWriteInFlight = [...inFlightRef.current].some(
      ({ note }) => note.id === currentNote.id && note.content !== currentNote.content
    );
    if (currentNote.content === lastContentRef.current && !differentWriteInFlight) {
      if (pendingRef.current?.id === currentNote.id) {
        if (timeoutRef.current !== null) clearTimeout(timeoutRef.current);
        timeoutRef.current = null;
        pendingRef.current = null;
      }
      return;
    }

    queuePending(currentNote);

    return () => {
      if (timeoutRef.current) {
        clearTimeout(timeoutRef.current);
      }
    };
  }, [currentNote, getState, flushLeftNote, queuePending]);

  // Unmount (app close, Forge switch reload) must also settle what is owed.
  // Kept separate from the effect above, whose cleanup runs on every keystroke.
  useEffect(
    () => () => {
      void flushPending().catch(() => {});
    },
    [flushPending]
  );
}
