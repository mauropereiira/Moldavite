import { render, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { getLastPersistedMarkdown } from '@/lib/fileSystem';
import { useNoteStore } from '@/stores/noteStore';
import type { NoteFile } from '@/types';

const invokeMock = vi.fn();

vi.mock('@/lib/ipc', () => ({
  safeInvoke: (...args: unknown[]) => invokeMock(...args),
}));

import { BacklinksSection } from './BacklinksSection';

const notes: NoteFile[] = [
  { name: 'alpha.md', path: 'notes/alpha.md', isDaily: false, isWeekly: false, isLocked: false },
  {
    name: '2026-W12.md',
    path: 'weekly/2026-W12.md',
    isDaily: false,
    isWeekly: true,
    isLocked: false,
  },
];

const indexed = [
  { fromPath: 'notes/alpha.md', fromNote: 'alpha.md', fromTitle: 'alpha', context: '' },
  { fromPath: 'weekly/2026-W12.md', fromNote: '2026-W12.md', fromTitle: '2026-W12', context: '' },
  { fromPath: 'notes/remote.md', fromNote: 'remote.md', fromTitle: 'remote', context: '' },
];

beforeEach(() => {
  invokeMock.mockReset();
  invokeMock.mockImplementation(async (command: string) => {
    if (command === 'get_backlinks') return indexed;
    if (command === 'read_note') throw new Error('the Index must not read note bodies');
    return undefined;
  });
  useNoteStore.setState({
    currentNote: {
      id: 'notes/target.md',
      title: 'Target',
      content: '<p></p>',
      isDaily: false,
      isWeekly: false,
    } as never,
  });
});

function renderSection(list: NoteFile[] = notes) {
  return render(
    <BacklinksSection notes={list} isCollapsed={false} onToggle={() => {}} onNoteClick={() => {}} />
  );
}

describe('BacklinksSection', () => {
  it('lists backlinks from the index without reading or adopting any note body', async () => {
    const view = renderSection();

    await waitFor(() => expect(view.getByText('alpha')).toBeTruthy());
    expect(invokeMock).toHaveBeenCalledWith('get_backlinks', { filename: 'target.md' });
    expect(invokeMock).not.toHaveBeenCalledWith('read_note', expect.anything());
    expect(getLastPersistedMarkdown('alpha.md', false)).toBeUndefined();
  });

  it('includes weekly notes the index reports', async () => {
    const view = renderSection();

    await waitFor(() => expect(view.getByText('2026-W12')).toBeTruthy());
  });

  it('never lists a note that is still in iCloud', async () => {
    const view = renderSection([
      ...notes,
      { ...notes[0], name: 'remote.md', path: 'notes/remote.md', notDownloaded: true },
    ]);

    await waitFor(() => expect(view.getByText('alpha')).toBeTruthy());
    expect(view.queryByText('remote')).toBeNull();
  });
});
