import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { markdownToHtml, readNoteWithMeta, writeNote } from '@/lib/fileSystem';
import { registerAutosavePendingProbe } from '@/lib/autosaveFlush';
import { reconcileExternalNoteChange } from '@/hooks/useForgeWatcher';
import { useNoteStore } from '@/stores/noteStore';
import type { Note } from '@/types';
import { ExternalChangeBanner } from './ExternalChangeBanner';

const invokeMock = vi.fn();

vi.mock('@/lib/ipc', () => ({
  safeInvoke: (...args: unknown[]) => invokeMock(...args),
}));

beforeEach(() => {
  invokeMock.mockReset();
  useNoteStore.setState({
    notes: [],
    openTabs: [],
    activeTabId: null,
    currentNote: null,
    externallyChanged: new Map(),
  });
  registerAutosavePendingProbe(() => null);
});

describe('ExternalChangeBanner', () => {
  it.each([
    ['daily/2026-09-27 (copy).md', '2026-09-27 (copy).md', true, false],
    ['weekly/2026-W39 (copy).md', '2026-W39 (copy).md', false, true],
  ])('resolves an edited %s against its own file', async (id, filename, isDaily, isWeekly) => {
    invokeMock.mockResolvedValueOnce({ content: 'old body', color: null, contentHash: 'old' });
    await readNoteWithMeta(filename, isDaily, isWeekly);
    const tab: Note = {
      id,
      title: filename.replace(/\.md$/, ''),
      content: markdownToHtml('my edit'),
      createdAt: new Date(0),
      updatedAt: new Date(0),
      isDaily,
      isWeekly,
    };
    useNoteStore.setState({ openTabs: [tab], activeTabId: id, currentNote: tab });
    invokeMock.mockResolvedValueOnce({ content: 'their body', color: null, contentHash: 'new' });
    invokeMock.mockResolvedValueOnce(null);

    await reconcileExternalNoteChange(id);
    expect(useNoteStore.getState().externallyChanged.has(id)).toBe(true);

    invokeMock.mockReset();
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'preserve_buffer_copy') return `${filename} (conflict).md`;
      if (command === 'read_note')
        return { content: 'their body', color: null, contentHash: 'new' };
      return [];
    });
    render(<ExternalChangeBanner />);
    fireEvent.click(screen.getByText('Use disk version'));

    await waitFor(() =>
      expect(useNoteStore.getState().currentNote?.content).toContain('their body')
    );
    expect(invokeMock).toHaveBeenCalledWith('preserve_buffer_copy', {
      filename,
      content: 'my edit',
      isDaily,
      isWeekly,
    });
    expect(invokeMock).toHaveBeenCalledWith('read_note', { filename, isDaily, isWeekly });
  });

  it('swaps in the other version when the autosave already saved the edit over it', async () => {
    const tab: Note = {
      id: 'notes/Shared.md',
      title: 'Shared',
      content: markdownToHtml('# Shared\n\nmy edit'),
      createdAt: new Date(0),
      updatedAt: new Date(0),
      isDaily: false,
      isWeekly: false,
    };
    invokeMock.mockResolvedValueOnce({
      contentHash: 'saved',
      conflictCopy: 'Shared (conflict 2026-12-21 1603).md',
    });
    await writeNote('Shared.md', '# Shared\n\nmy edit', false, false);
    useNoteStore.setState({
      openTabs: [tab],
      activeTabId: tab.id,
      currentNote: tab,
      externallyChanged: new Map([[tab.id, null]]),
    });
    let swapped = false;
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'swap_conflict_copy') {
        swapped = true;
        return 'theirs-hash';
      }
      if (command === 'read_note')
        return swapped
          ? { content: '# Shared\n\ntheir text', color: null, contentHash: 'theirs-hash' }
          : { content: '# Shared\n\nmy edit', color: null, contentHash: 'saved' };
      return [];
    });
    render(<ExternalChangeBanner />);
    fireEvent.click(screen.getByText('Use disk version'));

    await waitFor(() =>
      expect(useNoteStore.getState().currentNote?.content).toContain('their text')
    );
    expect(invokeMock).toHaveBeenCalledWith('swap_conflict_copy', {
      filename: 'Shared.md',
      copy: 'Shared (conflict 2026-12-21 1603).md',
      isDaily: false,
      isWeekly: false,
      noteHash: 'saved',
    });
    expect(invokeMock).not.toHaveBeenCalledWith('preserve_buffer_copy', expect.anything());
    expect(useNoteStore.getState().externallyChanged.has(tab.id)).toBe(false);
  });

  it('makes no copy of an edit the disk already holds', async () => {
    const tab: Note = {
      id: 'notes/Shared.md',
      title: 'Shared',
      content: markdownToHtml('# Shared\n\nmy edit'),
      createdAt: new Date(0),
      updatedAt: new Date(0),
      isDaily: false,
      isWeekly: false,
    };
    useNoteStore.setState({
      openTabs: [tab],
      activeTabId: tab.id,
      currentNote: tab,
      externallyChanged: new Map([[tab.id, null]]),
    });
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'preserve_buffer_copy') return 'Shared (conflict).md';
      if (command === 'read_note')
        return { content: '# Shared\n\nmy edit', color: null, contentHash: 'saved' };
      return [];
    });
    render(<ExternalChangeBanner />);
    fireEvent.click(screen.getByText('Use disk version'));

    await waitFor(() => expect(useNoteStore.getState().externallyChanged.has(tab.id)).toBe(false));
    expect(invokeMock).not.toHaveBeenCalledWith('preserve_buffer_copy', expect.anything());
    expect(useNoteStore.getState().currentNote?.content).toContain('my edit');
  });
});
