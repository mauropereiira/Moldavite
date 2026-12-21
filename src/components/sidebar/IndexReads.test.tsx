import { act, fireEvent, render, renderHook, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import { useSidebarTags } from '@/hooks/useSidebarTags';
import {
  markNoteTagsStale,
  useForgeStore,
  useNoteStore,
  useSettingsStore,
  useTagStore,
} from '@/stores';
import type { NoteFile } from '@/types';
import { BacklinksSection } from './BacklinksSection';

const file = (path: string): NoteFile => ({
  path,
  name: path.slice(path.lastIndexOf('/') + 1),
  isDaily: path.startsWith('daily/'),
  isWeekly: path.startsWith('weekly/'),
  isLocked: false,
  modifiedAt: 1,
});

const reads = () => vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'read_note').length;

beforeEach(() => {
  vi.useFakeTimers();
  useForgeStore.setState({ active: 'One' });
  useSettingsStore.setState({ tagsEnabled: true });
  useNoteStore.setState({ currentNote: null });
  useTagStore.setState({ allTags: new Map() });
  vi.mocked(invoke)
    .mockReset()
    .mockImplementation(async (cmd) =>
      cmd === 'read_note' ? { content: '#local', color: null, contentHash: 'h' } : []
    );
});

afterEach(() => {
  vi.useRealTimers();
  vi.mocked(invoke).mockReset();
});

const settle = () =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(500);
  });

function Index() {
  const notes = useNoteStore((state) => state.notes);
  useSidebarTags(notes);
  return <BacklinksSection notes={notes} isCollapsed onToggle={vi.fn()} onNoteClick={vi.fn()} />;
}

it('reads each note once on first open, one on save and none on reopen', async () => {
  const notes = Array.from({ length: 5000 }, (_, i) => file(`notes/${i}.md`));
  useNoteStore.setState({ notes });
  const first = render(<Index />);
  await settle();
  const cold = reads();
  expect(invoke).not.toHaveBeenCalledWith('get_backlinks', expect.anything());
  act(() => {
    useNoteStore.getState().openTab({
      id: notes[0].path,
      title: '0',
      content: '',
      isDaily: false,
      isWeekly: false,
      createdAt: new Date(),
      updatedAt: new Date(),
    });
    useNoteStore.getState().markNoteSaved(notes[0].path, '#local');
  });
  await settle();
  const saved = reads() - cold;
  first.unmount();
  render(<Index />);
  await settle();
  expect({ cold, saved, reopened: reads() - saved - cold }).toEqual({
    cold: 5000,
    saved: 1,
    reopened: 0,
  });
});

it('matches indexed filename and slug aliases by path in daily then title order', async () => {
  const target = file('notes/sub/Team Plan.md');
  const source = file('notes/sub/Alpha.md');
  const notes = [
    target,
    file('notes/Zed.md'),
    source,
    file('notes/Alpha.md'),
    file('daily/2026-01-01.md'),
    file('daily/2026-01-02.md'),
    file('weekly/2026-W01.md'),
    { ...file('notes/private.md'), isLocked: true },
    { ...file('notes/cloud.md'), notDownloaded: true },
  ];
  useNoteStore.getState().openTab({
    id: target.path,
    title: 'Team Plan',
    content: '',
    isDaily: false,
    isWeekly: false,
    createdAt: new Date(),
    updatedAt: new Date(),
  });
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd !== 'get_backlinks') return { content: '' };
    const { filename } = args as { filename: string };
    const paths =
      filename === target.name
        ? [source.path, 'notes/Zed.md']
        : filename === 'team-plan.md'
          ? [...notes.filter((n) => n.name !== 'Alpha.md').map((n) => n.path), 'notes/gone.md']
          : [];
    return paths.map((fromPath) => ({ fromPath, context: '[[Label|team-plan]]' }));
  });
  const click = vi.fn();
  render(
    <BacklinksSection notes={notes} isCollapsed={false} onToggle={vi.fn()} onNoteClick={click} />
  );
  await settle();
  expect(screen.getAllByRole('button').map((b) => b.textContent)).toEqual([
    'Backlinks',
    '2026-01-02',
    '2026-01-01',
    '2026-W01',
    'Alpha',
    'Zed',
  ]);
  fireEvent.click(screen.getByText('Alpha'));
  expect(click).toHaveBeenCalledWith(source);
  expect(reads()).toBe(0);
});

it('respects stale marks across mounts and drops locked, evicted and other Forge tags', async () => {
  const list = ['a', 'b', 'c', 'd'].map((name) => file(`notes/${name}.md`));
  const first = renderHook(() => useSidebarTags(list));
  await settle();
  first.unmount();
  vi.mocked(invoke).mockClear();
  markNoteTagsStale(list[0].path);
  const next = [
    list[0],
    { ...list[1], isLocked: true },
    { ...list[2], notDownloaded: true },
    list[3],
  ];
  const second = renderHook(() => useSidebarTags(next));
  await settle();
  expect(reads()).toBe(1);
  expect(second.result.current.getNoteTags(list[1].path)).toEqual([]);
  expect(second.result.current.getNoteTags(list[2].path)).toEqual([]);
  second.unmount();
  useForgeStore.setState({ active: 'Two' });
  vi.mocked(invoke).mockClear();
  renderHook(() => useSidebarTags(list));
  await settle();
  expect(reads()).toBe(4);
});

it('retries an interrupted stale read even when the mtime is unchanged', async () => {
  const list = [file('notes/edit.md')];
  const { rerender, result } = renderHook((notes) => useSidebarTags(notes), { initialProps: list });
  await settle();
  let resolve!: (value: unknown) => void;
  vi.mocked(invoke)
    .mockImplementationOnce(
      () =>
        new Promise((done) => {
          resolve = done;
        })
    )
    .mockResolvedValueOnce({ content: '#new', contentHash: 'new' });
  markNoteTagsStale(list[0].path);
  rerender([...list]);
  rerender([...list]);
  resolve({ content: '#old', contentHash: 'old' });
  await settle();
  expect(result.current.getNoteTags(list[0].path)).toEqual(['new']);
});
