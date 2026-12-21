/** Save-on-leave, stale navigation, locked-note routing, and the one startup note-list load. */

import { act, render, renderHook, screen } from '@testing-library/react';
import { SaveFailedBanner } from '@/components/editor/SaveFailedBanner';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useNoteStore } from '@/stores/noteStore';
import { useOverlayStore } from '@/stores/overlayStore';
import { useSettingsStore } from '@/stores/settingsStore';
import { useTemplateStore } from '@/stores/templateStore';
import { useToastStore } from '@/stores/toastStore';
import { useTaskStatusStore } from '@/stores/taskStatusStore';
import type { NoteFile } from '@/types';
import {
  flushPendingAutosave,
  getPendingAutosaveNoteId,
  registerAutosaveCloseGuard,
} from '@/lib/autosaveFlush';
import {
  discardLeaveSave,
  hasUnsavedEdits,
  heldLeaveSaveIds,
  retryFailedSave,
  saveFailedNoteAsCopy,
} from '@/lib/leaveSave';
import { useSaveFailureStore } from '@/stores/saveFailureStore';
import { NOTE_REMOVED_OUTSIDE } from '@/lib/fileSystem';
import { getLastPersistedMarkdown, htmlToMarkdown, markdownToHtml } from '@/lib/fileSystem';

const invokeMock = vi.fn();

vi.mock('@/lib/ipc', () => ({
  safeInvoke: (...args: unknown[]) => invokeMock(...args),
}));

import { initializeNotes, useNotes } from './useNotes';
import { autoSaveTiming, useAutoSave } from './useAutoSave';
import { useFolders } from './useFolders';
import { useTrash } from './useTrash';

const standalone = (name: string): NoteFile => ({
  name,
  path: `notes/${name}`,
  isDaily: false,
  isWeekly: false,
  isLocked: false,
});

let disk: Record<string, string> = {};
let writeError: Error | null = null;

function writes() {
  return invokeMock.mock.calls.filter(([command]) => command === 'write_note');
}

function lastWrite() {
  const all = writes();
  return all[all.length - 1]?.[1];
}

function renderNotes() {
  return renderHook(() => {
    const notes = useNotes();
    useAutoSave();
    return notes;
  });
}

beforeEach(() => {
  localStorage.clear();
  disk = {};
  writeError = null;
  invokeMock.mockReset();
  invokeMock.mockImplementation(async (command: string, payload?: { filename?: string }) => {
    if (command === 'read_note') {
      const content = disk[payload?.filename ?? ''] ?? '';
      return { content, color: null, contentHash: `hash:${content}` };
    }
    if (command === 'write_note') {
      if (writeError) throw writeError;
      return { contentHash: 'written', conflictCopy: null };
    }
    if (command === 'list_notes') return [];
    return undefined;
  });
  useTemplateStore.setState({ defaultDailyTemplate: null });
  autoSaveTiming.delayMs = 60_000;
  useSettingsStore.setState({ indexMode: 'overlay' });
  useOverlayStore.setState({ activeOverlay: null });
  useNoteStore.setState({
    notes: [],
    openTabs: [],
    activeTabId: null,
    currentNote: null,
    recentNoteIds: [],
    unlockedNotes: new Set(),
    externallyChanged: new Map(),
    savedContent: new Map(),
    pendingUnlock: null,
    isLoading: false,
    isSaving: false,
  });
  useToastStore.setState({ toasts: [] });
  useSaveFailureStore.setState({ failures: {} });
});

afterEach(() => {
  for (const id of heldLeaveSaveIds()) discardLeaveSave(id);
  vi.useRealTimers();
});

/** Leave `name` with `typed` in it while every write fails, so its save is held. */
async function holdSave(hook: ReturnType<typeof renderNotes>, name: string, typed: string) {
  writeError = new Error('disk full');
  await act(() => hook.result.current.loadNote(standalone(name)));
  act(() => useNoteStore.getState().updateNoteContent(typed, `notes/${name}`));
  await act(() => hook.result.current.loadNote(standalone('Elsewhere.md')));
  expect(heldLeaveSaveIds()).toContain(`notes/${name}`);
}

describe('save on leave', () => {
  it.each([false, true])(
    'keeps edits made while reopening the active note (saved during read: %s)',
    async (savedDuringRead) => {
      disk = { 'Reopened.md': 'before' };
      const hook = renderNotes();
      const file = standalone('Reopened.md');
      await act(() => hook.result.current.loadNote(file));
      const baseline = useNoteStore.getState().savedContent.get(file.path);
      let finishRead!: (result: unknown) => void;
      invokeMock.mockImplementationOnce(() => new Promise((resolve) => (finishRead = resolve)));
      let reopening!: Promise<void>;
      await act(async () => {
        reopening = hook.result.current.loadNote(file);
      });

      const typed = '<p>typed during read</p>';
      act(() => useNoteStore.getState().updateNoteContent(typed, file.path));
      if (savedDuringRead) await act(() => flushPendingAutosave());
      await act(async () => {
        finishRead({ content: 'before', color: null, contentHash: 'old-read' });
        await reopening;
      });

      expect(useNoteStore.getState().currentNote?.content).toBe(typed);
      expect(useNoteStore.getState().savedContent.get(file.path)).toBe(
        savedDuringRead ? typed : baseline
      );
      expect(getLastPersistedMarkdown(file.name, false, false)).toBe(
        savedDuringRead ? 'typed during read' : 'before'
      );
    }
  );

  it('does not write a note that was only viewed', async () => {
    disk = { 'Viewed.md': '| a | b |\n| - | - |\n| 1 | 2 |', 'Next.md': 'next' };
    const hook = renderNotes();

    await act(() => hook.result.current.loadNote(standalone('Viewed.md')));
    await act(() => hook.result.current.loadNote(standalone('Next.md')));

    expect(writes()).toHaveLength(0);
    expect(useNoteStore.getState().currentNote?.id).toBe('notes/Next.md');
  });

  it('writes an edited note once when leaving it', async () => {
    disk = { 'Edited.md': 'before', 'Other.md': 'other' };
    const hook = renderNotes();

    await act(() => hook.result.current.loadNote(standalone('Edited.md')));
    act(() => useNoteStore.getState().updateNoteContent('<p>typed</p>', 'notes/Edited.md'));
    await act(() => hook.result.current.loadNote(standalone('Other.md')));

    expect(writes()).toHaveLength(1);
    expect(writes()[0][1]).toMatchObject({ filename: 'Edited.md', content: 'typed' });
    expect(useNoteStore.getState().currentNote?.id).toBe('notes/Other.md');
  });

  it.each(['daily', 'weekly'] as const)(
    'retains an emptied %s note when deletion fails on leave and retries it',
    async (kind) => {
      vi.useFakeTimers();
      const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
      const stem = kind === 'daily' ? '2026-09-21' : '2026-W39';
      const file: NoteFile = {
        name: `${stem}.md`,
        path: `${kind}/${stem}.md`,
        isDaily: kind === 'daily',
        isWeekly: kind === 'weekly',
        isLocked: false,
        ...(kind === 'daily' ? { date: stem } : { week: stem }),
      };
      disk = { [file.name]: 'before' };
      useNoteStore.setState({ notes: [file] });
      const originalInvoke = invokeMock.getMockImplementation();
      if (!originalInvoke) throw new Error('Expected IPC mock');
      let deleteFails = true;
      invokeMock.mockImplementation(async (command, payload) => {
        if (command === 'delete_note' && deleteFails) throw new Error('directory read-only');
        return originalInvoke(command, payload);
      });
      const hook = renderNotes();
      await act(() => hook.result.current.loadNote(file));
      const baseline = useNoteStore.getState().savedContent.get(file.path);
      act(() => useNoteStore.getState().updateNoteContent('<p></p>', file.path));
      await act(() => hook.result.current.loadNote(standalone('Away.md')));

      expect(heldLeaveSaveIds()).toContain(file.path);
      expect(useNoteStore.getState().openTabs.find((tab) => tab.id === file.path)?.content).toBe(
        '<p></p>'
      );
      expect(useNoteStore.getState().savedContent.get(file.path)).toBe(baseline);
      expect(useSaveFailureStore.getState().failures[file.path]).toBeDefined();

      deleteFails = false;
      await act(() => retryFailedSave(file.path));
      expect(heldLeaveSaveIds()).not.toContain(file.path);
      expect(useNoteStore.getState().notes).not.toContainEqual(file);
      expect(useNoteStore.getState().savedContent.get(file.path)).toBe('<p></p>');
      expect(useSaveFailureStore.getState().failures[file.path]).toBeUndefined();
      expect(invokeMock.mock.calls.filter(([command]) => command === 'delete_note')).toHaveLength(
        2
      );
      consoleError.mockRestore();
    }
  );

  it('does not delete an empty daily note that was only viewed', async () => {
    const daily: NoteFile = {
      name: '2026-09-21.md',
      path: 'daily/2026-09-21.md',
      isDaily: true,
      isWeekly: false,
      isLocked: false,
      date: '2026-09-21',
    };
    useNoteStore.setState({ notes: [daily] });
    const hook = renderNotes();

    await act(() => hook.result.current.loadNote(daily));
    await act(() => hook.result.current.loadNote(standalone('Away.md')));

    expect(invokeMock).not.toHaveBeenCalledWith('delete_note', expect.anything());
    expect(writes()).toHaveLength(0);
  });

  it('keeps a daily note holding only a table not yet filled in, and deletes one emptied', async () => {
    const daily = (date: string): NoteFile => ({
      name: `${date}.md`,
      path: `daily/${date}.md`,
      isDaily: true,
      isWeekly: false,
      isLocked: false,
      date,
    });
    disk = { '2026-09-21.md': 'before', '2026-09-22.md': 'before' };
    useNoteStore.setState({ notes: [daily('2026-09-21'), daily('2026-09-22')] });
    const hook = renderNotes();
    const emptyTable =
      '<table><tbody><tr><th><p></p></th><th><p></p></th></tr>' +
      '<tr><td><p></p></td><td><p></p></td></tr></tbody></table><p></p>';

    await act(() => hook.result.current.loadNote(daily('2026-09-21')));
    act(() => useNoteStore.getState().updateNoteContent(emptyTable, 'daily/2026-09-21.md'));
    await act(() => hook.result.current.loadNote(daily('2026-09-22')));
    act(() => useNoteStore.getState().updateNoteContent('<p></p>', 'daily/2026-09-22.md'));
    await act(() => hook.result.current.loadNote(standalone('Away.md')));

    expect(writes()).toHaveLength(1);
    expect(lastWrite()).toMatchObject({ filename: '2026-09-21.md' });
    expect(lastWrite()?.content).toContain('|');
    const deletes = invokeMock.mock.calls.filter(([command]) => command === 'delete_note');
    expect(deletes).toHaveLength(1);
    expect(deletes[0][1]).toMatchObject({ filename: '2026-09-22.md' });
  });

  it('opens the next note when saving the previous one fails, then retries and reports once', async () => {
    vi.useFakeTimers();
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    disk = { 'Stuck.md': 'before', 'Fine.md': 'fine', 'Third.md': 'third' };
    writeError = new Error('disk full');
    const hook = renderNotes();

    await act(() => hook.result.current.loadNote(standalone('Stuck.md')));
    act(() => useNoteStore.getState().updateNoteContent('<p>keep me</p>', 'notes/Stuck.md'));
    await act(() => hook.result.current.loadNote(standalone('Fine.md')));

    const state = useNoteStore.getState();
    expect(state.currentNote?.id).toBe('notes/Fine.md');
    expect(state.openTabs.find((tab) => tab.id === 'notes/Stuck.md')?.content).toBe(
      '<p>keep me</p>'
    );
    expect(useToastStore.getState().toasts).toHaveLength(0);
    expect(writes()).toHaveLength(1);

    await act(() => vi.advanceTimersByTimeAsync(1000));
    expect(writes()).toHaveLength(2);
    await act(() => vi.advanceTimersByTimeAsync(2000));
    expect(writes()).toHaveLength(3);
    expect(useToastStore.getState().toasts).toHaveLength(0);
    await act(() => vi.advanceTimersByTimeAsync(4000));
    expect(writes()).toHaveLength(4);

    const [failure] = useToastStore.getState().toasts;
    expect(useToastStore.getState().toasts).toHaveLength(1);
    expect(failure.message).toContain('Stuck');
    expect(failure.actions?.map((action) => action.label)).toEqual(['Retry', 'Save as a copy']);

    act(() => useNoteStore.getState().switchTab('notes/Stuck.md'));
    await act(() => hook.result.current.loadNote(standalone('Third.md')));
    expect(useToastStore.getState().toasts).toHaveLength(1);

    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'preserve_buffer_copy') return 'Stuck 2026-09-23 0800.md';
      if (command === 'read_note') return { content: 'before', color: null, contentHash: 'b' };
      if (command === 'list_notes') return [];
      return undefined;
    });
    await act(async () => {
      failure.actions?.[1].onClick();
      await vi.runOnlyPendingTimersAsync();
    });

    expect(invokeMock).toHaveBeenCalledWith(
      'preserve_buffer_copy',
      expect.objectContaining({ filename: 'Stuck.md', content: 'keep me' })
    );
    const toasts = useToastStore.getState().toasts;
    expect(toasts.some((toast) => toast.actions)).toBe(false);
    expect(toasts[0]).toMatchObject({ type: 'success' });
    const stuck = useNoteStore.getState().openTabs.find((tab) => tab.id === 'notes/Stuck.md');
    expect(stuck?.content).toContain('before');
    expect(hasUnsavedEdits('notes/Stuck.md')).toBe(false);
    consoleError.mockRestore();
  });
});

describe('undated copies of a daily or weekly note (#170)', () => {
  const dailyFile = (stem: string, date?: string): NoteFile => ({
    name: `${stem}.md`,
    path: `daily/${stem}.md`,
    isDaily: true,
    isWeekly: false,
    isLocked: false,
    date,
  });
  const weeklyFile = (stem: string, week?: string): NoteFile => ({
    name: `${stem}.md`,
    path: `weekly/${stem}.md`,
    isDaily: false,
    isWeekly: true,
    isLocked: false,
    week,
  });
  const listedPaths = () => useNoteStore.getState().notes.map((note) => note.path);
  const deletes = () => invokeMock.mock.calls.filter(([command]) => command === 'delete_note');

  /** Empty `file` and settle it, by leaving it or by the autosave flush. */
  async function emptyAndSettle(
    hook: ReturnType<typeof renderNotes>,
    file: NoteFile,
    via: 'leave' | 'autosave'
  ) {
    await act(() => hook.result.current.loadNote(file));
    act(() => useNoteStore.getState().updateNoteContent('<p></p>', file.path));
    if (via === 'leave') {
      await act(() => hook.result.current.loadNote(standalone('Away.md')));
    } else {
      await act(() => flushPendingAutosave());
    }
  }

  for (const via of ['leave', 'autosave'] as const) {
    it(`emptying one of two undated daily copies keeps the other listed (${via})`, async () => {
      const copy = dailyFile('2026-09-27 (copy)');
      const conflict = dailyFile('2026-09-27 (conflict)');
      disk = { '2026-09-27 (copy).md': 'copy', '2026-09-27 (conflict).md': 'conflict' };
      useNoteStore.setState({ notes: [copy, conflict] });
      const hook = renderNotes();

      await emptyAndSettle(hook, copy, via);

      expect(deletes()).toHaveLength(1);
      expect(deletes()[0][1]).toMatchObject({ filename: '2026-09-27 (copy).md', isDaily: true });
      expect(listedPaths()).toEqual(['daily/2026-09-27 (conflict).md']);
    });

    it(`emptying the middle of three undated daily copies keeps the dated note and the other two (${via})`, async () => {
      const dated = dailyFile('2026-09-27', '2026-09-27');
      const a = dailyFile('2026-09-27 (copy)');
      const b = dailyFile('2026-09-27 (copy 2)');
      const c = dailyFile('2026-09-27 (conflict)');
      disk = {
        '2026-09-27.md': 'dated',
        '2026-09-27 (copy).md': 'a',
        '2026-09-27 (copy 2).md': 'b',
        '2026-09-27 (conflict).md': 'c',
      };
      useNoteStore.setState({ notes: [dated, a, b, c] });
      const hook = renderNotes();

      await emptyAndSettle(hook, b, via);

      expect(deletes()).toHaveLength(1);
      expect(deletes()[0][1]).toMatchObject({ filename: '2026-09-27 (copy 2).md' });
      expect(listedPaths()).toEqual([dated.path, a.path, c.path]);
    });

    it(`emptying a dated daily note keeps its undated copies listed (${via})`, async () => {
      const dated = dailyFile('2026-09-27', '2026-09-27');
      const copy = dailyFile('2026-09-27 (copy)');
      disk = { '2026-09-27.md': 'dated', '2026-09-27 (copy).md': 'copy' };
      useNoteStore.setState({ notes: [dated, copy] });
      const hook = renderNotes();

      await emptyAndSettle(hook, dated, via);

      expect(deletes()).toHaveLength(1);
      expect(deletes()[0][1]).toMatchObject({ filename: '2026-09-27.md' });
      expect(listedPaths()).toEqual([copy.path]);
    });

    it(`emptying one of two undated weekly copies keeps the other listed (${via})`, async () => {
      const dated = weeklyFile('2026-W39', '2026-W39');
      const copy = weeklyFile('2026-W39 (copy)');
      const conflict = weeklyFile('2026-W39 (conflict)');
      disk = {
        '2026-W39.md': 'dated',
        '2026-W39 (copy).md': 'copy',
        '2026-W39 (conflict).md': 'conflict',
      };
      useNoteStore.setState({ notes: [dated, copy, conflict] });
      const hook = renderNotes();

      await emptyAndSettle(hook, copy, via);

      expect(deletes()).toHaveLength(1);
      expect(deletes()[0][1]).toMatchObject({ filename: '2026-W39 (copy).md', isWeekly: true });
      expect(listedPaths()).toEqual([dated.path, conflict.path]);
    });
  }

  it('saving an undated copy with text in it neither duplicates nor drops a listed note', async () => {
    const copy = dailyFile('2026-09-27 (copy)');
    const conflict = dailyFile('2026-09-27 (conflict)');
    disk = { '2026-09-27 (copy).md': 'copy', '2026-09-27 (conflict).md': 'conflict' };
    useNoteStore.setState({ notes: [copy, conflict] });
    const hook = renderNotes();

    await act(() => hook.result.current.loadNote(conflict));
    act(() => useNoteStore.getState().updateNoteContent('<p>kept</p>', conflict.path));
    await act(() => hook.result.current.loadNote(standalone('Away.md')));

    expect(lastWrite()).toMatchObject({ filename: '2026-09-27 (conflict).md', content: 'kept' });
    expect(listedPaths()).toEqual([copy.path, conflict.path]);
  });
});

describe('held saves are never replaced by disk text', () => {
  it('reopens a closed held note from its held text and saves that text', async () => {
    vi.useFakeTimers();
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    disk = { 'Held.md': 'old disk text' };
    const hook = renderNotes();
    await holdSave(hook, 'Held.md', '<p>held words</p>');

    act(() => useNoteStore.getState().closeTab('notes/Held.md'));
    await act(() => hook.result.current.loadNote(standalone('Held.md')));
    expect(useNoteStore.getState().currentNote?.content).toBe('<p>held words</p>');

    writeError = null;
    await act(() => vi.advanceTimersByTimeAsync(1000));
    expect(lastWrite()).toMatchObject({ filename: 'Held.md', content: 'held words' });
    expect(heldLeaveSaveIds()).toHaveLength(0);
    consoleError.mockRestore();
  });

  it("keeps a new daily note's held text when Today is opened again", async () => {
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    const hook = renderNotes();
    const today = new Date(2026, 8, 23);
    await act(() => hook.result.current.loadDailyNote(today));
    act(() => useNoteStore.getState().updateNoteContent('<p>morning</p>', 'daily/2026-09-23.md'));
    writeError = new Error('disk full');
    await act(() => hook.result.current.loadNote(standalone('Elsewhere.md')));
    expect(heldLeaveSaveIds()).toEqual(['daily/2026-09-23.md']);

    await act(() => hook.result.current.loadDailyNote(today));
    expect(useNoteStore.getState().currentNote?.content).toBe('<p>morning</p>');

    act(() => useNoteStore.getState().closeTab('daily/2026-09-23.md'));
    await act(() => hook.result.current.loadDailyNote(today));

    expect(useNoteStore.getState().currentNote?.content).toBe('<p>morning</p>');
    expect(hasUnsavedEdits('daily/2026-09-23.md')).toBe(true);
    consoleError.mockRestore();
  });
});

describe('writes that race new typing', () => {
  it('keeps text typed while the leave write was in flight', async () => {
    disk = { 'Racing.md': 'start' };
    let finishWrite!: () => void;
    const hook = renderNotes();
    await act(() => hook.result.current.loadNote(standalone('Racing.md')));
    act(() => useNoteStore.getState().updateNoteContent('<p>first</p>', 'notes/Racing.md'));
    invokeMock.mockImplementation(async (command: string, payload?: { filename?: string }) => {
      if (command === 'read_note') {
        return { content: disk[payload?.filename ?? ''] ?? '', color: null, contentHash: 'h' };
      }
      if (command === 'write_note' && writes().length === 1) {
        await new Promise<void>((resolve) => {
          finishWrite = resolve;
        });
      }
      if (command === 'write_note') return { contentHash: 'w', conflictCopy: null };
      return undefined;
    });

    let leaving!: Promise<void>;
    act(() => {
      leaving = hook.result.current.loadNote(standalone('Next.md'));
    });
    await act(async () => {});
    act(() =>
      useNoteStore.getState().updateNoteContent('<p>first and more</p>', 'notes/Racing.md')
    );
    await act(async () => {});
    finishWrite();
    await act(() => leaving);
    await act(async () => {});

    expect(lastWrite()).toMatchObject({
      filename: 'Racing.md',
      content: 'first and more',
    });
    expect(getPendingAutosaveNoteId()).toBeNull();
  });

  it('saves an open tab with unsaved edits before the window closes', async () => {
    useNoteStore.setState({
      openTabs: [
        {
          id: 'notes/Loose.md',
          title: 'Loose',
          content: '<p>never autosaved</p>',
          createdAt: new Date(0),
          updatedAt: new Date(0),
          isDaily: false,
          isWeekly: false,
        },
      ],
      savedContent: new Map([['notes/Loose.md', '<p>on disk</p>']]),
    });
    let onClose!: (event: { preventDefault: () => void }) => Promise<void>;
    const destroy = vi.fn(async () => {});
    const stopGuard = await registerAutosaveCloseGuard({
      onCloseRequested: async (handler) => {
        onClose = handler as typeof onClose;
        return () => {};
      },
      destroy,
    });

    await act(() => onClose({ preventDefault: vi.fn() }));

    expect(lastWrite()).toMatchObject({ filename: 'Loose.md', content: 'never autosaved' });
    expect(destroy).toHaveBeenCalledOnce();
    stopGuard();
  });
});

describe('the calendar task dot', () => {
  it('follows a daily note written or deleted on leave', async () => {
    const day: NoteFile = {
      name: '2026-09-21.md',
      path: 'daily/2026-09-21.md',
      isDaily: true,
      isWeekly: false,
      isLocked: false,
      date: '2026-09-21',
    };
    disk = { '2026-09-21.md': '- [ ] buy', 'Other.md': 'other' };
    useNoteStore.setState({ notes: [day] });
    const hook = renderNotes();
    await act(() => hook.result.current.loadNote(day));
    expect(useTaskStatusStore.getState().hasIncompleteTasks('2026-09-21')).toBe(true);

    const checked = (useNoteStore.getState().currentNote?.content ?? '').replace(
      'data-checked="false"',
      'data-checked="true"'
    );
    act(() => useNoteStore.getState().updateNoteContent(checked, day.path));
    await act(() => hook.result.current.loadNote(standalone('Other.md')));
    expect(lastWrite()).toMatchObject({ content: '- [x] buy' });
    expect(useTaskStatusStore.getState().hasIncompleteTasks('2026-09-21')).toBe(false);

    useTaskStatusStore.getState().setTaskStatus('2026-09-21', { totalTasks: 1, completedTasks: 0 });
    await act(() => hook.result.current.loadNote(day));
    act(() => useNoteStore.getState().updateNoteContent('', day.path));
    await act(() => hook.result.current.loadNote(standalone('Other.md')));
    expect(invokeMock).toHaveBeenCalledWith('delete_note', expect.anything());
    expect(useTaskStatusStore.getState().taskStatusByDate.has('2026-09-21')).toBe(false);
  });
});

describe('undoing back to the saved text', () => {
  it.each([false, true])(
    'saves an undo behind an in-flight autosave before leaving (debounce elapsed: %s)',
    async (debounceElapsed) => {
      vi.useFakeTimers();
      autoSaveTiming.delayMs = 300;
      disk = { 'Undo.md': 'start', 'Other.md': 'other' };
      let finishWrite!: () => void;
      invokeMock.mockImplementation(
        async (command: string, payload?: { filename: string; content?: string }) => {
          const filename = payload?.filename ?? '';
          if (command === 'read_note') {
            const content = disk[filename] ?? '';
            return { content, color: null, contentHash: `hash:${content}` };
          }
          if (command === 'write_note') {
            if (payload?.content === 'AB') {
              await new Promise<void>((resolve) => (finishWrite = resolve));
            }
            disk[filename] = payload?.content ?? '';
            return { contentHash: `hash:${disk[filename]}`, conflictCopy: null };
          }
          return undefined;
        }
      );
      const hook = renderNotes();
      await act(() => hook.result.current.loadNote(standalone('Undo.md')));
      act(() => useNoteStore.getState().updateNoteContent('<p>A</p>', 'notes/Undo.md'));
      await act(() => flushPendingAutosave());
      act(() => useNoteStore.getState().updateNoteContent('<p>AB</p>', 'notes/Undo.md'));
      await act(() => vi.advanceTimersByTimeAsync(300));
      expect(writes()).toHaveLength(2);

      act(() => useNoteStore.getState().updateNoteContent('<p>A</p>', 'notes/Undo.md'));
      const pendingAfterUndo = getPendingAutosaveNoteId();
      if (debounceElapsed) await act(() => vi.advanceTimersByTimeAsync(300));
      let leaving!: Promise<void>;
      await act(async () => {
        leaving = hook.result.current.loadNote(standalone('Other.md'));
      });
      await act(async () => {
        finishWrite();
        await leaving;
      });
      await act(() => flushPendingAutosave());

      expect(disk['Undo.md']).toBe('A');
      expect(pendingAfterUndo).toBe('notes/Undo.md');
      expect(getPendingAutosaveNoteId()).toBeNull();
      expect(useNoteStore.getState().currentNote?.id).toBe('notes/Other.md');
    }
  );

  const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 40)));

  it('saves an undo made while the leave write is in flight', async () => {
    disk = { 'A.md': 'start', 'B.md': 'b' };
    const backend = invokeMock.getMockImplementation();
    if (!backend) throw new Error('No IPC mock');
    const write = { finish: () => {} };
    invokeMock.mockImplementation(
      async (command: string, payload?: { filename?: string; content?: string }) => {
        if (command === 'write_note') {
          if (payload?.content === 'Xa1') await new Promise<void>((r) => (write.finish = r));
          disk[payload?.filename ?? ''] = payload?.content ?? '';
        }
        return backend(command, payload);
      }
    );
    const hook = renderNotes();
    await act(() => hook.result.current.loadNote(standalone('A.md')));
    act(() => useNoteStore.getState().updateNoteContent('<p>a1</p>', 'notes/A.md'));
    await act(() => flushPendingAutosave());
    act(() => useNoteStore.getState().updateNoteContent('<p>Xa1</p>', 'notes/A.md'));

    let leaving!: Promise<void>;
    await act(async () => {
      leaving = hook.result.current.loadNote(standalone('B.md'));
    });
    act(() => useNoteStore.getState().updateNoteContent('<p>a1</p>', 'notes/A.md'));
    await act(async () => {
      write.finish();
      await leaving;
    });
    await settle();

    expect(disk['A.md']).toBe('a1');
    expect(writes().map(([, payload]) => payload.content)).toEqual(['a1', 'Xa1', 'a1']);
  });

  it('writes nothing more when the user leaves after undoing to what autosave wrote', async () => {
    autoSaveTiming.delayMs = 10;
    disk = { 'Edited.md': 'start', 'Other.md': 'other' };
    const hook = renderNotes();
    await act(() => hook.result.current.loadNote(standalone('Edited.md')));
    act(() => useNoteStore.getState().updateNoteContent('<p>A</p>', 'notes/Edited.md'));
    await settle();
    expect(writes()).toHaveLength(1);

    act(() => useNoteStore.getState().updateNoteContent('<p>AB</p>', 'notes/Edited.md'));
    act(() => useNoteStore.getState().updateNoteContent('<p>A</p>', 'notes/Edited.md'));
    expect(getPendingAutosaveNoteId()).toBeNull();
    await act(() => hook.result.current.loadNote(standalone('Other.md')));
    await settle();

    expect(writes()).toHaveLength(1);
    expect(lastWrite()).toMatchObject({ filename: 'Edited.md', content: 'A' });
  });

  it('writes nothing when every edit since opening was undone', async () => {
    disk = { 'Edited.md': 'start', 'Other.md': 'other' };
    const hook = renderNotes();
    await act(() => hook.result.current.loadNote(standalone('Edited.md')));
    const opened = useNoteStore.getState().currentNote?.content ?? '';
    act(() => useNoteStore.getState().updateNoteContent('<p>startX</p>', 'notes/Edited.md'));
    act(() => useNoteStore.getState().updateNoteContent(opened, 'notes/Edited.md'));
    await act(() => hook.result.current.loadNote(standalone('Other.md')));
    await settle();

    expect(writes()).toHaveLength(0);
  });

  it('leaves the last text on disk through rapid typing, undoing and switching', async () => {
    autoSaveTiming.delayMs = 5;
    disk = { 'A.md': 'a', 'B.md': 'b' };
    invokeMock.mockImplementation(
      async (command: string, payload?: { filename?: string; content?: string }) => {
        const filename = payload?.filename ?? '';
        if (command === 'write_note') {
          disk[filename] = payload?.content ?? '';
          return { contentHash: 'w', conflictCopy: null };
        }
        if (command === 'read_note') {
          return { content: disk[filename] ?? '', color: null, contentHash: `h:${disk[filename]}` };
        }
        if (command === 'list_notes') return [];
        return undefined;
      }
    );
    const hook = renderNotes();
    const texts = ['<p>one</p>', '<p>two</p>', '<p>three</p>'];
    let seed = 7;
    const next = (n: number) => (seed = (seed * 48271) % 2147483647) % n;
    const lastText: Record<string, string> = {};
    for (let step = 0; step < 40; step++) {
      const name = next(2) === 0 ? 'A.md' : 'B.md';
      await act(() => hook.result.current.loadNote(standalone(name)));
      const opened = useNoteStore.getState().currentNote?.content ?? '';
      for (let edit = next(4); edit >= 0; edit--) {
        const text = texts[next(texts.length)];
        act(() => useNoteStore.getState().updateNoteContent(text, `notes/${name}`));
        lastText[name] = text;
      }
      if (next(2) === 0) {
        act(() => useNoteStore.getState().updateNoteContent(opened, `notes/${name}`));
        lastText[name] = opened;
      }
      if (next(3) === 0) await settle();
    }
    await act(() => hook.result.current.loadNote(standalone('Neither.md')));
    await settle();

    for (const [name, text] of Object.entries(lastText)) {
      expect(markdownToHtml(disk[name])).toBe(markdownToHtml(htmlToMarkdown(text)));
    }
  });
});

describe('held saves and structural changes', () => {
  it('refuses to rename a note whose save is held', async () => {
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    const hook = renderNotes();
    await holdSave(hook, 'Named.md', '<p>held</p>');
    act(() => useNoteStore.getState().closeTab('notes/Named.md'));

    await expect(
      act(() => hook.result.current.renameNote(standalone('Named.md'), 'Renamed'))
    ).rejects.toThrow('Save pending changes');
    expect(invokeMock).not.toHaveBeenCalledWith('rename_note', expect.anything());
    consoleError.mockRestore();
  });

  it('refuses to rename a folder holding a held save', async () => {
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    const hook = renderNotes();
    await holdSave(hook, 'Box/Inside.md', '<p>held</p>');
    act(() => useNoteStore.getState().closeTab('notes/Box/Inside.md'));
    const folders = renderHook(() => useFolders());

    await expect(
      act(() => folders.result.current.renameExistingFolder('Box', 'Crate'))
    ).rejects.toThrow('Save pending changes');
    expect(invokeMock).not.toHaveBeenCalledWith('rename_folder', expect.anything());
    consoleError.mockRestore();
  });

  it('drops held saves inside a folder moved to the trash', async () => {
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    const hook = renderNotes();
    await holdSave(hook, 'Bin/Doomed.md', '<p>held</p>');
    act(() => useNoteStore.getState().closeTab('notes/Bin/Doomed.md'));
    invokeMock.mockImplementation(async () => []);
    const trash = renderHook(() => useTrash());

    await act(() => trash.result.current.trashFolder('Bin'));

    expect(invokeMock).toHaveBeenCalledWith('trash_folder', { path: 'Bin' });
    expect(heldLeaveSaveIds()).toHaveLength(0);
    consoleError.mockRestore();
  });
});

describe('closing with a held save', () => {
  it('retries at once, blocks the close while it fails, and closes after it saves', async () => {
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    disk = { 'Held.md': 'before', 'Else.md': 'else' };
    writeError = new Error('disk full');
    const hook = renderNotes();
    await act(() => hook.result.current.loadNote(standalone('Held.md')));
    act(() => useNoteStore.getState().updateNoteContent('<p>held text</p>', 'notes/Held.md'));
    await act(() => hook.result.current.loadNote(standalone('Else.md')));
    expect(writes()).toHaveLength(1);

    let onClose!: (event: { preventDefault: () => void }) => Promise<void>;
    const destroy = vi.fn(async () => {});
    const stopGuard = await registerAutosaveCloseGuard({
      onCloseRequested: async (handler) => {
        onClose = handler as typeof onClose;
        return () => {};
      },
      destroy,
    });

    await act(() => onClose({ preventDefault: vi.fn() }));
    expect(writes()).toHaveLength(2);
    expect(destroy).not.toHaveBeenCalled();
    const [failure] = useToastStore.getState().toasts;
    expect(failure.message).toContain('Held');
    expect(failure.actions?.map((action) => action.label)).toEqual(['Retry', 'Save as a copy']);

    writeError = null;
    await act(() => onClose({ preventDefault: vi.fn() }));
    expect(writes()[2][1]).toMatchObject({ filename: 'Held.md', content: 'held text' });
    expect(destroy).toHaveBeenCalledOnce();
    expect(useToastStore.getState().toasts.some((toast) => toast.actions)).toBe(false);
    stopGuard();
    consoleError.mockRestore();
  });
});

describe('closing a tab whose autosave fails', () => {
  it('holds the edit for retry instead of losing it to typing in another note', async () => {
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    disk = { 'Other.md': 'other', 'Draft.md': 'draft' };
    const hook = renderNotes();
    await act(() => hook.result.current.loadNote(standalone('Other.md')));
    await act(() => hook.result.current.loadNote(standalone('Draft.md'), true));
    act(() => useNoteStore.getState().updateNoteContent('<p>important</p>', 'notes/Draft.md'));

    writeError = new Error('disk full');
    await act(async () => {
      useNoteStore.getState().closeTab('notes/Draft.md');
    });
    await act(async () => {});
    writeError = null;
    act(() => useNoteStore.getState().updateNoteContent('<p>typing</p>', 'notes/Other.md'));

    expect(heldLeaveSaveIds()).toContain('notes/Draft.md');
    expect(hasUnsavedEdits('notes/Draft.md')).toBe(true);

    await act(() => new Promise((resolve) => setTimeout(resolve, 1100)));
    expect(
      writes().some(
        ([, payload]) => payload.filename === 'Draft.md' && payload.content === 'important'
      )
    ).toBe(true);
    expect(heldLeaveSaveIds()).not.toContain('notes/Draft.md');
    consoleError.mockRestore();
  });

  it.each([false, true])(
    'holds an edit whose write fails only after typing began in another note (window closing: %s)',
    async (closingWindow) => {
      const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
      disk = { 'Other.md': 'other', 'Draft.md': 'draft' };
      const hook = renderNotes();
      await act(() => hook.result.current.loadNote(standalone('Other.md')));
      await act(() => hook.result.current.loadNote(standalone('Draft.md'), true));
      act(() => useNoteStore.getState().updateNoteContent('<p>important</p>', 'notes/Draft.md'));
      const backend = invokeMock.getMockImplementation();
      if (!backend) throw new Error('No IPC mock');
      let failDraft!: () => void;
      invokeMock.mockImplementation(async (command: string, payload?: { filename?: string }) => {
        if (command === 'write_note' && payload?.filename === 'Draft.md') {
          if (!failDraft) await new Promise<void>((resolve) => (failDraft = resolve));
          throw new Error('disk full');
        }
        return backend(command, payload);
      });

      await act(async () => {
        useNoteStore.getState().closeTab('notes/Draft.md');
      });
      act(() => useNoteStore.getState().updateNoteContent('<p>typing</p>', 'notes/Other.md'));
      let onClose!: (event: { preventDefault: () => void }) => Promise<void>;
      const destroy = vi.fn(async () => {});
      const stopGuard = await registerAutosaveCloseGuard({
        onCloseRequested: async (handler) => {
          onClose = handler as typeof onClose;
          return () => {};
        },
        destroy,
      });
      let closing: Promise<void> = Promise.resolve();
      if (closingWindow) closing = onClose({ preventDefault: vi.fn() });
      await act(async () => {
        failDraft();
        await closing;
      });
      await act(async () => {});

      expect(heldLeaveSaveIds()).toContain('notes/Draft.md');
      expect(hasUnsavedEdits('notes/Draft.md')).toBe(true);
      expect(destroy).not.toHaveBeenCalled();
      stopGuard();
      consoleError.mockRestore();
    }
  );

  it('holds a failed edit on the last tab closed', async () => {
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    disk = { 'Only.md': 'only' };
    const hook = renderNotes();
    await act(() => hook.result.current.loadNote(standalone('Only.md')));
    act(() => useNoteStore.getState().updateNoteContent('<p>last words</p>', 'notes/Only.md'));

    writeError = new Error('disk full');
    await act(async () => {
      useNoteStore.getState().closeTab('notes/Only.md');
    });
    await act(async () => {});

    expect(useNoteStore.getState().currentNote).toBeNull();
    expect(heldLeaveSaveIds()).toContain('notes/Only.md');
    consoleError.mockRestore();
  });
});

describe('navigation', () => {
  it('ignores a load that finishes after a newer one', async () => {
    let releaseSlow!: () => void;
    let slowStarted!: () => void;
    const slowReading = new Promise<void>((resolve) => {
      slowStarted = resolve;
    });
    invokeMock.mockImplementation(async (command: string, payload?: { filename?: string }) => {
      if (command !== 'read_note') return undefined;
      if (payload?.filename === 'Slow.md') {
        slowStarted();
        await new Promise<void>((resolve) => {
          releaseSlow = resolve;
        });
      }
      return { content: payload?.filename ?? '', color: null, contentHash: 'h' };
    });
    const hook = renderNotes();

    let slow!: Promise<void>;
    act(() => {
      slow = hook.result.current.loadNote(standalone('Slow.md'));
    });
    await act(() => slowReading);
    await act(() => hook.result.current.loadNote(standalone('Fast.md')));
    releaseSlow();
    await act(() => slow);

    const state = useNoteStore.getState();
    expect(state.currentNote?.id).toBe('notes/Fast.md');
    expect(state.openTabs.map((tab) => tab.id)).toEqual(['notes/Fast.md']);
  });

  it('addresses a new daily note by its daily/ path, like the note list', async () => {
    const hook = renderNotes();

    await act(() => hook.result.current.loadDailyNote(new Date(2026, 8, 22)));
    expect(useNoteStore.getState().currentNote?.id).toBe('daily/2026-09-22.md');

    await act(() =>
      hook.result.current.loadNote({
        name: '2026-09-22.md',
        path: 'daily/2026-09-22.md',
        isDaily: true,
        isWeekly: false,
        isLocked: false,
        date: '2026-09-22',
      })
    );
    expect(useNoteStore.getState().openTabs).toHaveLength(1);
  });

  it('sends a locked note to the unlock prompt instead of opening it blank', async () => {
    const locked: NoteFile = { ...standalone('Secret.md'), isLocked: true };
    useNoteStore.setState({ notes: [locked] });
    const hook = renderNotes();

    await act(() => hook.result.current.loadNote({ ...locked, isLocked: false }));

    expect(invokeMock).not.toHaveBeenCalledWith('read_note', expect.anything());
    expect(useNoteStore.getState().currentNote).toBeNull();
    expect(useNoteStore.getState().pendingUnlock).toEqual(locked);
    expect(useOverlayStore.getState().activeOverlay).toBe('index');
    // Opened only to ask, so a cancel closes it again.
    expect(useNoteStore.getState().pendingUnlockOpenedIndex).toBe(true);
  });

  it('leaves an Index that was already open when a locked note there is tapped', async () => {
    const locked: NoteFile = { ...standalone('Secret.md'), isLocked: true };
    useNoteStore.setState({ notes: [locked] });
    useOverlayStore.setState({ activeOverlay: 'index' });
    const hook = renderNotes();

    await act(() => hook.result.current.loadNote(locked));

    expect(useNoteStore.getState().pendingUnlock).toEqual(locked);
    expect(useNoteStore.getState().pendingUnlockOpenedIndex).toBe(false);
  });
});

describe('note-list initialization', () => {
  it('names a damaged settings file instead of showing an empty Forge', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    const damaged =
      "Moldavite's settings file can't be read: it is damaged (EOF while parsing). Fix or remove config.json in Moldavite's settings folder, then restart.";
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'list_notes') throw damaged;
      return undefined;
    });

    await act(() => initializeNotes());

    expect(useToastStore.getState().toasts.map((toast) => toast.message)).toEqual([damaged]);
    error.mockRestore();
  });

  it('still lists the notes when the Forge folders cannot be created', async () => {
    const logged = vi.spyOn(console, 'error').mockImplementation(() => {});
    const note = standalone('Kept.md');
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'ensure_directories') throw 'Permission denied';
      if (command === 'list_notes') return [note];
      return undefined;
    });

    await act(() => initializeNotes());

    expect(useNoteStore.getState().notes).toEqual([note]);
    expect(useToastStore.getState().toasts).toEqual([]);
    logged.mockRestore();
  });

  it('loads once for the app, however many components use the hook', async () => {
    renderHook(() => {
      useNotes();
      useNotes();
      useNotes();
    });
    await act(async () => {});
    expect(invokeMock).not.toHaveBeenCalledWith('list_notes');

    await act(() => Promise.all([initializeNotes(), initializeNotes()]));

    expect(invokeMock.mock.calls.filter(([command]) => command === 'list_notes')).toHaveLength(1);
    expect(
      invokeMock.mock.calls.filter(([command]) => command === 'ensure_directories')
    ).toHaveLength(1);
  });
});

describe('the warning on a note whose save failed', () => {
  const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 40)));
  const failure = (id: string) => useSaveFailureStore.getState().failures[id];

  it('appears when autosave fails, with no toast, and goes when Try again saves', async () => {
    autoSaveTiming.delayMs = 10;
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    disk = { 'Open.md': 'before' };
    const hook = renderNotes();
    await act(() => hook.result.current.loadNote(standalone('Open.md')));
    writeError = new Error('disk full');
    act(() => useNoteStore.getState().updateNoteContent('<p>typed</p>', 'notes/Open.md'));
    await settle();

    expect(failure('notes/Open.md')).toBe('disk full');
    expect(useToastStore.getState().toasts).toHaveLength(0);

    writeError = null;
    await act(() => retryFailedSave('notes/Open.md'));
    expect(failure('notes/Open.md')).toBeUndefined();
    expect(lastWrite()).toMatchObject({ filename: 'Open.md', content: 'typed' });
    expect(hasUnsavedEdits('notes/Open.md')).toBe(false);
    consoleError.mockRestore();
  });

  it('shows and keeps an edit whose note was removed on disk while it saved', async () => {
    autoSaveTiming.delayMs = 10;
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    disk = { 'Gone.md': 'before' };
    const hook = renderNotes();
    await act(() => hook.result.current.loadNote(standalone('Gone.md')));
    // What write_note answers when the note vanishes mid-save (notes.rs).
    writeError = new Error('The note was removed or renamed on disk while saving');
    act(() => useNoteStore.getState().updateNoteContent('<p>keep me</p>', 'notes/Gone.md'));
    await settle();

    render(<SaveFailedBanner />);
    expect(screen.getByRole('status')).toHaveTextContent(
      "Couldn't save this note: The note was removed or renamed on disk while saving. " +
        'Your changes are kept here until it saves.'
    );
    expect(useNoteStore.getState().currentNote?.content).toContain('keep me');
    expect(hasUnsavedEdits('notes/Gone.md')).toBe(true);
    expect(screen.getByRole('button', { name: 'Try again' })).toBeEnabled();
    expect(screen.getByRole('button', { name: 'Save as a copy' })).toBeEnabled();

    // Try again recreates the note with the kept text.
    writeError = null;
    await act(() => retryFailedSave('notes/Gone.md'));
    expect(lastWrite()).toMatchObject({ filename: 'Gone.md', content: 'keep me' });
    expect(failure('notes/Gone.md')).toBeUndefined();
    expect(screen.queryByRole('status')).toBeNull();
    consoleError.mockRestore();
  });

  it('holds an edit whose folder-Forge note was removed outside, and Try again recreates it', async () => {
    autoSaveTiming.delayMs = 10;
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    disk = { 'Gone.md': 'before' };
    const hook = renderNotes();
    await act(() => hook.result.current.loadNote(standalone('Gone.md')));
    // What write_note answers in a folder Forge instead of recreating the note (notes.rs).
    writeError = new Error(NOTE_REMOVED_OUTSIDE);
    act(() => useNoteStore.getState().updateNoteContent('<p>keep me</p>', 'notes/Gone.md'));
    await settle();

    render(<SaveFailedBanner />);
    expect(screen.getByRole('status')).toHaveTextContent(
      "Couldn't save this note: The note was deleted or moved outside Moldavite. " +
        'Your changes are kept here until it saves.'
    );
    expect(lastWrite()).toMatchObject({ baseHash: 'hash:before', existed: true, recreate: false });

    // Try again may create the note again, but still against the version it
    // was read from, so one the provider brought back becomes a conflict copy.
    writeError = null;
    await act(() => retryFailedSave('notes/Gone.md'));
    expect(lastWrite()).toMatchObject({
      filename: 'Gone.md',
      content: 'keep me',
      baseHash: 'hash:before',
      recreate: true,
    });
    expect(failure('notes/Gone.md')).toBeUndefined();

    // Only that one save.
    act(() => useNoteStore.getState().updateNoteContent('<p>keep me too</p>', 'notes/Gone.md'));
    await settle();
    expect(lastWrite()).toMatchObject({ recreate: false, existed: true });
    consoleError.mockRestore();
  });

  it('saves an edit whose note was removed on disk as a copy from the warning', async () => {
    autoSaveTiming.delayMs = 10;
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    disk = { 'Gone.md': 'before' };
    const hook = renderNotes();
    await act(() => hook.result.current.loadNote(standalone('Gone.md')));
    writeError = new Error('The note was removed or renamed on disk while saving');
    act(() => useNoteStore.getState().updateNoteContent('<p>keep me</p>', 'notes/Gone.md'));
    await settle();
    expect(failure('notes/Gone.md')).toBeDefined();

    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'preserve_buffer_copy') return 'Gone 2026-12-21 1200.md';
      if (command === 'read_note') return { content: '', color: null, contentHash: 'empty' };
      if (command === 'list_notes') return [];
      return undefined;
    });
    await act(() => saveFailedNoteAsCopy('notes/Gone.md'));

    expect(invokeMock).toHaveBeenCalledWith(
      'preserve_buffer_copy',
      expect.objectContaining({ filename: 'Gone.md', content: 'keep me' })
    );
    expect(failure('notes/Gone.md')).toBeUndefined();
    expect(useToastStore.getState().toasts.map((toast) => toast.message)).toContain(
      'Saved your changes as Gone 2026-12-21 1200.md'
    );
    consoleError.mockRestore();
  });

  it('goes by itself when the next autosave works', async () => {
    autoSaveTiming.delayMs = 10;
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    disk = { 'Open.md': 'before' };
    const hook = renderNotes();
    await act(() => hook.result.current.loadNote(standalone('Open.md')));
    writeError = new Error('disk full');
    act(() => useNoteStore.getState().updateNoteContent('<p>one</p>', 'notes/Open.md'));
    await settle();
    expect(failure('notes/Open.md')).toBe('disk full');

    writeError = null;
    act(() => useNoteStore.getState().updateNoteContent('<p>one two</p>', 'notes/Open.md'));
    await settle();
    expect(failure('notes/Open.md')).toBeUndefined();
    consoleError.mockRestore();
  });

  it('keeps a held note on screen to its warning, without the toast it gets out of sight', async () => {
    vi.useFakeTimers();
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    disk = { 'Stuck.md': 'before', 'Fine.md': 'fine' };
    const hook = renderNotes();
    await holdSave(hook, 'Stuck.md', '<p>keep me</p>');
    expect(failure('notes/Stuck.md')).toBe('disk full');

    act(() => useNoteStore.getState().switchTab('notes/Stuck.md'));
    await act(() => vi.advanceTimersByTimeAsync(7000));
    expect(writes().length).toBeGreaterThan(1);
    expect(useToastStore.getState().toasts).toHaveLength(0);
    expect(failure('notes/Stuck.md')).toBe('disk full');
    consoleError.mockRestore();
  });

  it('saves the text as a copy from the warning when the note itself will not save', async () => {
    autoSaveTiming.delayMs = 10;
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    disk = { 'Open.md': 'before' };
    const hook = renderNotes();
    await act(() => hook.result.current.loadNote(standalone('Open.md')));
    writeError = new Error('disk full');
    act(() => useNoteStore.getState().updateNoteContent('<p>keep me</p>', 'notes/Open.md'));
    await settle();
    expect(failure('notes/Open.md')).toBe('disk full');

    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'preserve_buffer_copy') return 'Open 2026-10-06 0900.md';
      if (command === 'read_note') return { content: 'before', color: null, contentHash: 'b' };
      if (command === 'list_notes') return [];
      return undefined;
    });
    await act(() => saveFailedNoteAsCopy('notes/Open.md'));

    expect(invokeMock).toHaveBeenCalledWith(
      'preserve_buffer_copy',
      expect.objectContaining({ filename: 'Open.md', content: 'keep me' })
    );
    expect(failure('notes/Open.md')).toBeUndefined();
    expect(heldLeaveSaveIds()).not.toContain('notes/Open.md');
    expect(useNoteStore.getState().currentNote?.content).toContain('before');
    consoleError.mockRestore();
  });

  it.each(['the copy', 'the reread of the note'])(
    'keeps text typed while %s is in progress',
    async (step) => {
      autoSaveTiming.delayMs = 10;
      const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
      disk = { 'Open.md': 'before' };
      const hook = renderNotes();
      await act(() => hook.result.current.loadNote(standalone('Open.md')));
      writeError = new Error('disk full');
      act(() => useNoteStore.getState().updateNoteContent('<p>copy me</p>', 'notes/Open.md'));
      await settle();

      let release!: () => void;
      const gate = new Promise<void>((resolve) => (release = resolve));
      invokeMock.mockImplementation(async (command: string) => {
        if (command === 'preserve_buffer_copy') {
          if (step === 'the copy') await gate;
          return 'Open copy.md';
        }
        if (command === 'read_note') {
          if (step !== 'the copy') await gate;
          return { content: 'before', color: null, contentHash: 'b' };
        }
        if (command === 'write_note') throw new Error('disk full');
        if (command === 'list_notes') return [];
        return undefined;
      });
      let copying!: Promise<void>;
      act(() => {
        copying = saveFailedNoteAsCopy('notes/Open.md');
      });
      await act(async () => {});
      act(() =>
        useNoteStore.getState().updateNoteContent('<p>copy me plus newer text</p>', 'notes/Open.md')
      );
      await act(async () => {
        release();
        await copying;
      });

      expect(useNoteStore.getState().currentNote?.content).toBe('<p>copy me plus newer text</p>');
      expect(hasUnsavedEdits('notes/Open.md')).toBe(true);
      consoleError.mockRestore();
    }
  );
});
