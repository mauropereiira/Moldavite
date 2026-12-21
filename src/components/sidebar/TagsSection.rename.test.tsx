/** A global tag rename must reach a note's open tab, or the tab's next save reverses it. */

import { act, fireEvent, render, renderHook, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { useNoteStore } from '@/stores/noteStore';
import { useToastStore } from '@/stores/toastStore';
import { useSaveFailureStore } from '@/stores/saveFailureStore';
import { flushPendingAutosave } from '@/lib/autosaveFlush';
import type { NoteFile } from '@/types';

const invokeMock = vi.fn();
vi.mock('@/lib/ipc', () => ({
  safeInvoke: (...args: unknown[]) => invokeMock(...args),
}));

import { TagsSection } from './TagsSection';
import { useNotes } from '@/hooks/useNotes';
import { autoSaveTiming, useAutoSave } from '@/hooks/useAutoSave';

const project: NoteFile = {
  name: 'Project.md',
  path: 'notes/Project.md',
  isDaily: false,
  isWeekly: false,
  isLocked: false,
};

let disk: Record<string, string>;

beforeEach(() => {
  disk = { 'Project.md': 'project #old' };
  invokeMock.mockReset();
  invokeMock.mockImplementation(async (command: string, args: Record<string, unknown>) => {
    if (command === 'list_notes') return [project];
    if (command === 'read_note') {
      const content = disk[args.filename as string] ?? '';
      return { content, color: null, contentHash: `hash:${content}` };
    }
    if (command === 'write_note') {
      const filename = args.filename as string;
      if (args.baseHash !== `hash:${disk[filename]}`)
        disk[`${filename} (conflict)`] = disk[filename];
      disk[filename] = args.content as string;
      return { contentHash: `hash:${args.content}`, conflictCopy: null };
    }
    if (command === 'take_agent_write') return null;
    return undefined;
  });
  autoSaveTiming.delayMs = 60_000;
  useNoteStore.setState({
    notes: [project],
    openTabs: [],
    activeTabId: null,
    currentNote: null,
    recentNoteIds: [],
    unlockedNotes: new Set(),
    externallyChanged: new Map(),
    savedContent: new Map(),
  });
  useToastStore.setState({ toasts: [] });
  useSaveFailureStore.setState({ failures: {} });
});

async function renameOldToNew() {
  render(
    <TagsSection
      allTags={new Map([['old', 1]])}
      selectedTag={null}
      selectedTags={[]}
      tagSearchQuery=""
      isCollapsed={false}
      onToggle={() => {}}
      onSelectTag={() => {}}
      onToggleTag={() => {}}
      onClearFilter={() => {}}
      onSearchChange={() => {}}
    />
  );
  fireEvent.contextMenu(screen.getByText('#old'));
  fireEvent.click(screen.getByText('Rename tag'));
  fireEvent.change(screen.getByPlaceholderText('New tag name'), { target: { value: 'new' } });
  await act(async () => {
    fireEvent.click(screen.getByText('Rename'));
  });
  await act(async () => {
    await vi.waitFor(() => expect(screen.queryByText('Renaming...')).toBeNull());
  });
}

function openProject() {
  const hook = renderHook(() => {
    const notes = useNotes();
    useAutoSave();
    return notes;
  });
  return act(() => hook.result.current.loadNote(project));
}

describe('renaming a tag while its note is open', () => {
  it('shows the new tag in a clean tab, so the next edit keeps it', async () => {
    await openProject();

    await renameOldToNew();
    expect(disk['Project.md']).toBe('project #new');
    const tab = useNoteStore.getState().currentNote;
    if (!tab) throw new Error('No note is open');
    expect(tab.content).toContain('#new');

    act(() => useNoteStore.getState().updateNoteContent(`${tab.content}<p>more</p>`, tab.id));
    await act(() => flushPendingAutosave());

    expect(disk['Project.md']).toContain('#new');
    expect(disk['Project.md']).toContain('more');
    expect(disk['Project.md (conflict)']).toBeUndefined();
  });

  it('asks about a tab with unsaved edits instead of overwriting either side', async () => {
    await openProject();
    act(() =>
      useNoteStore.getState().updateNoteContent('<p>project #old typed</p>', 'notes/Project.md')
    );

    await renameOldToNew();

    expect(useNoteStore.getState().currentNote?.content).toBe('<p>project #old typed</p>');
    expect(useNoteStore.getState().externallyChanged.has('notes/Project.md')).toBe(true);
    await act(() => flushPendingAutosave());
    expect(disk['Project.md (conflict)']).toBe('project #new');
  });
});
