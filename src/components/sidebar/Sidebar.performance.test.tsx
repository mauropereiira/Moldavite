import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import * as press from '@/hooks/useLongPress';
import {
  useFolderStore,
  useNoteSelectionStore,
  useNoteStore,
  useSettingsStore,
  useToastStore,
} from '@/stores';
import type { NoteFile } from '@/types';
import { Sidebar } from './Sidebar';

const files = (count: number): NoteFile[] =>
  Array.from({ length: count }, (_, i) => ({
    path: `notes/N${i}.md`,
    name: `N${i}.md`,
    isDaily: false,
    isWeekly: false,
    isLocked: false,
  }));

beforeEach(() => {
  vi.mocked(invoke)
    .mockReset()
    .mockImplementation(async (cmd) =>
      cmd === 'list_folders' ? [{ name: 'Box', path: 'Box', children: [] }] : []
    );
  useSettingsStore.setState({
    showFoldersSection: false,
    tagsEnabled: false,
    showBacklinksSection: false,
    sortOption: 'name-asc',
  });
  useFolderStore.setState({
    sectionsCollapsed: { notes: true, folders: true, daily: true, tags: true, backlinks: true },
  });
  useToastStore.setState({ toasts: [] });
  useNoteStore.setState({ openTabs: [], currentNote: null, activeTabId: null });
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.mocked(invoke).mockReset();
});

const settle = () => act(async () => {});

it('skips folded Notes and Daily rows and updates only the saved row when open', async () => {
  const notes = files(1000);
  notes.push({ ...notes[0], path: 'daily/2026-01-01.md', name: '2026-01-01.md', isDaily: true });
  useNoteStore.setState({ notes });
  const rows = vi.spyOn(press, 'useLongPress');
  const { container } = render(<Sidebar />);
  await settle();
  const mounted = container.querySelectorAll('.note-card').length;
  rows.mockClear();
  act(() => useNoteStore.getState().markNoteSaved(notes[0].path, 'one'));
  const folded = rows.mock.calls.length;
  fireEvent.click(screen.getByText('Notes'));
  fireEvent.click(screen.getByText('Daily'));
  expect(container.querySelectorAll('.note-card')).toHaveLength(1001);
  rows.mockClear();
  act(() => useNoteStore.getState().markNoteSaved(notes[0].path, 'two'));
  expect({ mounted, folded, expanded: rows.mock.calls.length }).toEqual({
    mounted: 0,
    folded: 0,
    expanded: 1,
  });
});

it('extends Shift selection using the latest visible order', async () => {
  const notes = files(4);
  useNoteStore.setState({ notes });
  render(<Sidebar />);
  await settle();
  fireEvent.click(screen.getByText('Notes'));
  fireEvent.click(screen.getByText('N0'), { shiftKey: true });
  act(() => useNoteStore.getState().setNotes([notes[0], notes[2], notes[3]]));
  fireEvent.click(screen.getByText('N2'), { shiftKey: true });
  expect([...useNoteSelectionStore.getState().selectedIds]).toEqual([notes[0].path, notes[2].path]);
});

it('drops a folded anchor from Shift selection', async () => {
  const notes = files(3);
  notes[2] = { ...notes[2], folderPath: 'Box', path: 'notes/Box/N2.md' };
  useNoteStore.setState({ notes });
  useSettingsStore.setState({ showFoldersSection: true });
  useFolderStore.setState({ expandedFolders: ['Box'] });
  render(<Sidebar />);
  await settle();
  fireEvent.click(screen.getByText('Notes'));
  fireEvent.click(screen.getByText('N0'), { shiftKey: true });
  fireEvent.click(screen.getByText('Notes'));
  fireEvent.click(screen.getByText('Folders'));
  fireEvent.click(screen.getByText('N2'), { shiftKey: true });
  expect([...useNoteSelectionStore.getState().selectedIds]).toEqual([notes[0].path, notes[2].path]);
});

it.each(['trash', 'move'])('refreshes once after bulk %s including a failure', async (action) => {
  const notes = files(5000).map((n) => ({
    ...n,
    folderPath: 'From',
    path: 'notes/From/' + n.name,
  }));
  useNoteStore.setState({ notes });
  const addToast = vi.spyOn(useToastStore.getState(), 'addToast').mockClear();
  useNoteSelectionStore.getState().replace(notes.slice(0, 100).map((n) => n.path));
  render(<Sidebar />);
  await settle();
  const commands: string[] = [];
  let attempted = 0;
  let records = 0;
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    commands.push(cmd);
    if (cmd === 'list_notes') {
      const current = useNoteStore.getState().notes;
      records += current.length;
      return current;
    }
    if (cmd === action + '_note') {
      attempted++;
      if (attempted === 50) throw new Error('refused');
      return action === 'move'
        ? 'notes/Box/' + (args as { notePath: string }).notePath.split('/').pop()
        : 'trash-' + attempted;
    }
    return [];
  });
  const toolbar = within(screen.getByRole('toolbar', { name: 'Bulk note actions' }));
  if (action === 'trash') {
    fireEvent.click(toolbar.getByText('Trash'));
    const confirmation = screen
      .getByText('Trash Notes')
      .closest<HTMLElement>('.modal-content-enter');
    if (!confirmation) throw new Error('Missing trash confirmation');
    fireEvent.click(within(confirmation).getByRole('button', { name: 'Trash' }));
  } else {
    fireEvent.click(toolbar.getByText('Move to folder'));
    fireEvent.click(screen.getByText('Box'));
    fireEvent.click(screen.getByText('Move'));
  }
  await settle();
  expect(attempted).toBe(100);
  expect(useNoteStore.getState().notes).toContainEqual(notes[49]);
  expect(useToastStore.getState().toasts[0].message).toBe('Failed to ' + action + ' 1 note');
  const lists = commands.filter((cmd) => cmd.startsWith('list_'));
  expect({ lists: lists.length, records, toasts: addToast.mock.calls.length }).toEqual({
    lists: action === 'trash' ? 2 : 1,
    records: action === 'trash' ? 4901 : 5000,
    toasts: 1,
  });
  expect(commands.indexOf('list_notes')).toBe(100);
  expect(lists.includes('list_trash')).toBe(action === 'trash');
});
