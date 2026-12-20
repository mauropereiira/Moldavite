import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { markdownToHtml, readNoteWithMeta } from '@/lib/fileSystem';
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
});
