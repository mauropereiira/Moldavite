import { act, renderHook, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, onTestFinished, vi } from 'vitest';
import {
  getLastPersistedMarkdown,
  markdownToHtml,
  deleteNote,
  readNoteWithMeta,
  writeNote,
} from '@/lib/fileSystem';
import {
  registerAutosaveBaselineReset,
  registerAutosaveFlush,
  registerAutosavePathChange,
  registerAutosavePendingProbe,
} from '@/lib/autosaveFlush';
import { applyCloudChange, loadDownloadedNote } from '@/lib/cloudNotes';
import { useForgeStore } from '@/stores/forgeStore';
import { useNoteColorsStore } from '@/stores/noteColorsStore';
import { useNoteStore } from '@/stores/noteStore';
import { takeNoteTagsStale } from '@/stores/tagStore';
import { useToastStore } from '@/stores/toastStore';
import type { Note } from '@/types';

const invokeMock = vi.fn();

vi.mock('@/lib/ipc', () => ({
  safeInvoke: (...args: unknown[]) => invokeMock(...args),
}));

const eventHandlers = new Map<string, (event: { payload: unknown }) => void>();

vi.mock('@tauri-apps/api/event', () => ({
  listen: async (name: string, handler: (event: { payload: unknown }) => void) => {
    eventHandlers.set(name, handler);
    return () => eventHandlers.delete(name);
  },
}));

import { reconcileExternalNoteChange, useForgeWatcher } from './useForgeWatcher';

const dailyTab = (content: string): Note => ({
  id: '2026-07-31.md',
  title: 'July 31, 2026',
  content,
  createdAt: new Date(0),
  updatedAt: new Date(0),
  isDaily: true,
  isWeekly: false,
  date: '2026-07-31',
});

beforeEach(() => {
  invokeMock.mockReset();
  useNoteStore.setState({
    notes: [],
    openTabs: [],
    activeTabId: null,
    currentNote: null,
    externallyChanged: new Map(),
  });
  useToastStore.setState({ toasts: [] });
});

describe('external Forge watcher reconciliation', () => {
  it('silently applies an attributed clean change, resets the baseline, and names the client in a toast', async () => {
    invokeMock.mockResolvedValueOnce({ content: 'old body', color: null, contentHash: 'old-hash' });
    await readNoteWithMeta('2026-07-31.md', true, false);
    const tab = dailyTab(markdownToHtml('old body'));
    useNoteStore.setState({ openTabs: [tab], activeTabId: tab.id, currentNote: tab });
    invokeMock.mockResolvedValueOnce({
      content: 'agent body',
      color: null,
      contentHash: 'new-hash',
    });
    invokeMock.mockResolvedValueOnce({ client: 'Claude Code' });
    const reset = vi.fn();
    const unregisterReset = registerAutosaveBaselineReset(reset);
    const unregisterProbe = registerAutosavePendingProbe(() => null);

    await reconcileExternalNoteChange('daily/2026-07-31.md');

    const current = useNoteStore.getState().currentNote;
    expect(current?.content).toContain('agent body');
    expect(current?.externalRev).toBe(1);
    expect(useNoteStore.getState().externallyChanged.has(tab.id)).toBe(false);
    expect(getLastPersistedMarkdown('2026-07-31.md', true, false)).toBe('agent body');
    expect(reset).toHaveBeenCalledWith(tab.id, current?.content, false);
    expect(useToastStore.getState().toasts[0]).toMatchObject({
      type: 'success',
      message: 'Claude Code updated this note.',
    });
    expect(invokeMock).toHaveBeenLastCalledWith('take_agent_write', {
      relPath: 'daily/2026-07-31.md',
      contentHash: 'new-hash',
    });
    unregisterProbe();
    unregisterReset();
  });

  it('sanitizes a legacy HTML-bodied external change before applying it', async () => {
    invokeMock.mockResolvedValueOnce({ content: 'old body', color: null, contentHash: 'old-hash' });
    await readNoteWithMeta('2026-07-31.md', true, false);
    const tab = dailyTab(markdownToHtml('old body'));
    useNoteStore.setState({ openTabs: [tab], activeTabId: tab.id, currentNote: tab });
    const legacyHtml =
      '<p>Hello</p><script>alert(1)</script><img src="x.png" onerror="alert(2)" alt="">';
    invokeMock.mockResolvedValueOnce({
      content: legacyHtml,
      color: null,
      contentHash: 'new-hash',
    });
    invokeMock.mockResolvedValueOnce(null);
    const unregisterProbe = registerAutosavePendingProbe(() => null);

    await reconcileExternalNoteChange('daily/2026-07-31.md');

    const current = useNoteStore.getState().currentNote;
    expect(current?.content).not.toContain('<script>');
    expect(current?.content).not.toContain('onerror');
    expect(current?.content).toContain('<p>Hello</p>');
    unregisterProbe();
  });

  it('leaves a dirty standalone buffer untouched and records the attributed client', async () => {
    invokeMock.mockResolvedValueOnce({ content: 'old body', color: null, contentHash: 'old-hash' });
    await readNoteWithMeta('folder/note.md', false, false);
    const tab: Note = {
      ...dailyTab(markdownToHtml('my edit')),
      id: 'notes/folder/note.md',
      title: 'note',
      isDaily: false,
      date: undefined,
    };
    useNoteStore.setState({ openTabs: [tab], activeTabId: tab.id, currentNote: tab });
    const unregisterProbe = registerAutosavePendingProbe(() => null);
    invokeMock.mockResolvedValueOnce({
      content: 'agent body',
      color: null,
      contentHash: 'agent-hash',
    });
    invokeMock.mockResolvedValueOnce({ client: 'Claude Code' });

    await reconcileExternalNoteChange('notes/folder/note.md');

    expect(useNoteStore.getState().currentNote?.content).toBe(tab.content);
    expect(useNoteStore.getState().externallyChanged.has(tab.id)).toBe(true);
    expect(useNoteStore.getState().externallyChanged.get(tab.id)).toBe('Claude Code');
    expect(getLastPersistedMarkdown('folder/note.md', false, false)).toBe('old body');
    expect(invokeMock).toHaveBeenCalledTimes(3);
    unregisterProbe();
  });

  it('uses generic attribution for a dirty change without a matching marker', async () => {
    invokeMock.mockResolvedValueOnce({ content: 'old body', color: null, contentHash: 'old-hash' });
    await readNoteWithMeta('folder/note.md', false, false);
    const tab: Note = {
      ...dailyTab(markdownToHtml('my edit')),
      id: 'notes/folder/note.md',
      title: 'note',
      isDaily: false,
      date: undefined,
    };
    useNoteStore.setState({ openTabs: [tab], activeTabId: tab.id, currentNote: tab });
    const unregisterProbe = registerAutosavePendingProbe(() => null);
    invokeMock.mockResolvedValueOnce({
      content: 'external body',
      color: null,
      contentHash: 'external-hash',
    });
    invokeMock.mockResolvedValueOnce(null);

    await reconcileExternalNoteChange('notes/folder/note.md');

    expect(useNoteStore.getState().externallyChanged.has(tab.id)).toBe(true);
    expect(useNoteStore.getState().externallyChanged.get(tab.id)).toBeNull();
    expect(getLastPersistedMarkdown('folder/note.md', false, false)).toBe('old body');
    unregisterProbe();
  });

  it('reloads an untouched tab whose Markdown does not survive the HTML round trip', async () => {
    // `_hi_` renders to <em>hi</em>, which Turndown writes back as `*hi*`
    // (emDelimiter). Comparing the round-tripped buffer against the raw disk
    // string used to report this untouched note as dirty on every agent write.
    invokeMock.mockResolvedValueOnce({
      content: 'a _lossy_ line',
      color: null,
      contentHash: 'old-hash',
    });
    await readNoteWithMeta('2026-07-31.md', true, false);
    const tab = dailyTab(markdownToHtml('a _lossy_ line'));
    useNoteStore.setState({ openTabs: [tab], activeTabId: tab.id, currentNote: tab });
    invokeMock.mockResolvedValueOnce({
      content: 'agent body',
      color: null,
      contentHash: 'new-hash',
    });
    invokeMock.mockResolvedValueOnce(null);
    const unregisterProbe = registerAutosavePendingProbe(() => null);

    await reconcileExternalNoteChange('daily/2026-07-31.md');

    expect(useNoteStore.getState().externallyChanged.has(tab.id)).toBe(false);
    expect(useNoteStore.getState().currentNote?.content).toContain('agent body');
    unregisterProbe();
  });

  it('treats a queued debounce as dirty even when HTML matches persisted Markdown', async () => {
    invokeMock.mockResolvedValueOnce({
      content: 'same body',
      color: null,
      contentHash: 'same-hash',
    });
    await readNoteWithMeta('2026-W31.md', false, true);
    const tab: Note = {
      ...dailyTab(markdownToHtml('same body')),
      id: 'weekly/2026-W31.md',
      isDaily: false,
      isWeekly: true,
      date: undefined,
      week: '2026-W31',
    };
    useNoteStore.setState({ openTabs: [tab], activeTabId: tab.id, currentNote: tab });
    const unregisterProbe = registerAutosavePendingProbe(() => tab.id);
    invokeMock.mockResolvedValueOnce({
      content: 'same body',
      color: null,
      contentHash: 'incoming-hash',
    });
    invokeMock.mockResolvedValueOnce(null);

    await reconcileExternalNoteChange('weekly/2026-W31.md');

    expect(useNoteStore.getState().externallyChanged.has(tab.id)).toBe(true);
    expect(invokeMock).toHaveBeenCalledTimes(3);
    unregisterProbe();
  });

  it('preserves typing that starts while a clean external read is in flight', async () => {
    invokeMock.mockResolvedValueOnce({
      content: 'old body',
      color: null,
      contentHash: 'old-hash',
    });
    await readNoteWithMeta('2026-07-31.md', true, false);
    const tab = dailyTab(markdownToHtml('old body'));
    useNoteStore.setState({ openTabs: [tab], activeTabId: tab.id, currentNote: tab });

    let resolveIncoming!: (value: { content: string; color: null; contentHash: string }) => void;
    invokeMock.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveIncoming = resolve;
        })
    );
    let pendingId: string | null = null;
    const unregisterProbe = registerAutosavePendingProbe(() => pendingId);
    const reset = vi.fn();
    const unregisterReset = registerAutosaveBaselineReset(reset);

    const reconciliation = reconcileExternalNoteChange('daily/2026-07-31.md');
    await vi.waitFor(() => expect(invokeMock).toHaveBeenCalledTimes(2));

    const typed = markdownToHtml('typed while disk read was pending');
    useNoteStore.getState().updateNoteContent(typed, tab.id);
    pendingId = tab.id;
    resolveIncoming({ content: 'external body', color: null, contentHash: 'external-hash' });
    await reconciliation;

    const state = useNoteStore.getState();
    const persisted = getLastPersistedMarkdown('2026-07-31.md', true, false);
    unregisterProbe();
    unregisterReset();

    expect(state.currentNote?.content).toBe(typed);
    expect(state.externallyChanged.has(tab.id)).toBe(true);
    expect(persisted).toBe('old body');
    expect(reset).not.toHaveBeenCalled();
  });
});

describe('external watcher: missing files and own writes', () => {
  const goneTab = (content: string): Note => ({
    id: 'notes/Gone.md',
    title: 'Gone',
    content,
    createdAt: new Date(0),
    updatedAt: new Date(0),
    isDaily: false,
    isWeekly: false,
  });

  async function openWithBaseline(content: string) {
    invokeMock.mockResolvedValueOnce({ content: 'body', color: null, contentHash: 'gone-hash' });
    await readNoteWithMeta('Gone.md', false, false);
    const tab = goneTab(content);
    useNoteStore.setState({ openTabs: [tab], activeTabId: tab.id, currentNote: tab });
    return tab;
  }

  function diskIsGone() {
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'read_note')
        return { content: '', color: null, contentHash: 'empty-hash', missing: true };
      if (command === 'list_notes') return [];
      return undefined;
    });
  }

  it('closes an unedited tab whose file disappeared instead of blanking it', async () => {
    await openWithBaseline(markdownToHtml('body'));
    diskIsGone();

    await reconcileExternalNoteChange('notes/Gone.md');

    const state = useNoteStore.getState();
    expect(state.openTabs).toHaveLength(0);
    expect(state.currentNote).toBeNull();
  });

  // An empty note's hash is the empty hash, which a missing note reads as too.
  it('closes an unedited empty note whose file disappeared', async () => {
    invokeMock.mockResolvedValueOnce({ content: '', color: null, contentHash: 'empty-hash' });
    await readNoteWithMeta('Gone.md', false, false);
    const tab = goneTab('');
    useNoteStore.setState({ openTabs: [tab], activeTabId: tab.id, currentNote: tab });
    diskIsGone();

    await reconcileExternalNoteChange('notes/Gone.md');

    expect(useNoteStore.getState().openTabs).toHaveLength(0);
  });

  it('loads an empty downloaded note into its placeholder even when the list missed it', async () => {
    const placeholder: Note = { ...goneTab(''), id: 'notes/Remote.md', cloudPending: true };
    useNoteStore.setState({ openTabs: [placeholder], activeTabId: placeholder.id });
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'read_note') {
        return { content: '', color: null, contentHash: 'empty-hash', missing: false };
      }
      if (command === 'list_notes') return [];
      return undefined;
    });

    expect(await loadDownloadedNote('notes/Remote.md')).toBe(true);
    expect(useNoteStore.getState().openTabs.map((tab) => tab.id)).toEqual(['notes/Remote.md']);
  });

  it('closes a placeholder whose note was confirmed gone', async () => {
    const placeholder: Note = { ...goneTab(''), id: 'notes/Remote.md', cloudPending: true };
    useNoteStore.setState({ openTabs: [placeholder], activeTabId: placeholder.id });
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'read_note') {
        return { content: '', color: null, contentHash: 'empty-hash', missing: true };
      }
      if (command === 'list_notes') return [];
      return undefined;
    });

    expect(await loadDownloadedNote('notes/Remote.md')).toBe(false);
    expect(useNoteStore.getState().openTabs).toHaveLength(0);
  });

  // Seen with mocked IPC: an incomplete list made an empty read look deleted.
  it('keeps a tab whose file reads empty when the backend did not find it absent', async () => {
    await openWithBaseline(markdownToHtml('body'));
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'read_note') {
        return { content: '', color: null, contentHash: 'empty-hash', missing: false };
      }
      if (command === 'list_notes') return [];
      return undefined;
    });

    await reconcileExternalNoteChange('notes/Gone.md');

    expect(useNoteStore.getState().openTabs.map((tab) => tab.id)).toEqual(['notes/Gone.md']);
  });

  it('keeps an edited tab whose file disappeared and warns once', async () => {
    const tab = await openWithBaseline('<p>my edits</p>');
    diskIsGone();

    await reconcileExternalNoteChange('notes/Gone.md');
    await reconcileExternalNoteChange('notes/Gone.md');

    const state = useNoteStore.getState();
    expect(state.currentNote?.content).toBe('<p>my edits</p>');
    expect(state.externallyChanged.has(tab.id)).toBe(false);
    expect(useToastStore.getState().toasts).toEqual([
      expect.objectContaining({
        type: 'warning',
        message: 'Gone was deleted or moved outside Moldavite',
      }),
    ]);
  });

  function lockedElsewhere() {
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'read_note')
        return { content: '', color: null, contentHash: 'empty-hash', missing: true };
      if (command === 'list_notes')
        return [
          {
            name: 'Gone.md',
            path: 'notes/Gone.md',
            isDaily: false,
            isWeekly: false,
            isLocked: true,
          },
        ];
      return undefined;
    });
  }

  it('closes an unedited tab whose note was locked on another device instead of blanking it', async () => {
    await openWithBaseline(markdownToHtml('body'));
    lockedElsewhere();

    await reconcileExternalNoteChange('notes/Gone.md');

    expect(useNoteStore.getState().openTabs).toHaveLength(0);
  });

  it('keeps an edited tab whose note was locked on another device and warns', async () => {
    await openWithBaseline('<p>my edits</p>');
    lockedElsewhere();

    await reconcileExternalNoteChange('notes/Gone.md');

    expect(useNoteStore.getState().currentNote?.content).toBe('<p>my edits</p>');
    expect(useToastStore.getState().toasts).toEqual([expect.objectContaining({ type: 'warning' })]);
  });

  it('leaves a note unlocked for viewing alone when its locked file changes', async () => {
    const tab = await openWithBaseline('<p>decrypted text</p>');
    useNoteStore.setState({ unlockedNotes: new Set([tab.id]) });
    lockedElsewhere();
    invokeMock.mockClear();

    await reconcileExternalNoteChange('notes/Gone.md');

    const state = useNoteStore.getState();
    expect(state.currentNote?.content).toBe('<p>decrypted text</p>');
    expect(state.externallyChanged.has(tab.id)).toBe(false);
    expect(useToastStore.getState().toasts).toHaveLength(0);
    expect(invokeMock).not.toHaveBeenCalledWith('read_note', expect.anything());
  });

  it('ignores a change whose body is the one it last read', async () => {
    const tab = await openWithBaseline('<p>my edits</p>');
    invokeMock.mockResolvedValueOnce({ content: 'body', color: null, contentHash: 'gone-hash' });

    await reconcileExternalNoteChange('notes/Gone.md');

    expect(useNoteStore.getState().externallyChanged.has(tab.id)).toBe(false);
    expect(useToastStore.getState().toasts).toHaveLength(0);
  });
});

describe('external watcher: notes renamed elsewhere', () => {
  const oldTab = (content: string): Note => ({
    id: 'notes/Old.md',
    title: 'Old',
    content,
    createdAt: new Date(0),
    updatedAt: new Date(0),
    isDaily: false,
    isWeekly: false,
  });
  const listed = (path: string) => ({
    name: path.split('/').pop(),
    path,
    isDaily: false,
    isWeekly: false,
    isLocked: false,
  });
  let pathChanges: string[];

  beforeEach(() => {
    pathChanges = [];
    registerAutosavePendingProbe(() => null);
    registerAutosavePathChange({
      begin: (id) => pathChanges.push(`begin ${id}`),
      commit: async (from, to) => {
        pathChanges.push(`commit ${from} -> ${to}`);
      },
      abort: async (id) => {
        pathChanges.push(`abort ${id}`);
      },
    });
    useForgeStore.setState({ forges: [] });
  });

  async function open(content: string) {
    invokeMock.mockResolvedValueOnce({ content: 'body', color: null, contentHash: 'body-hash' });
    await readNoteWithMeta('Old.md', false, false);
    const tab = oldTab(content);
    useNoteStore.setState({
      notes: [listed('notes/Old.md')] as never,
      openTabs: [tab],
      activeTabId: tab.id,
      currentNote: tab,
    });
    return tab;
  }

  function disk(files: Record<string, string>) {
    invokeMock.mockImplementation(async (command: string, args?: { filename?: string }) => {
      if (command === 'read_note') {
        const body = files[`notes/${args?.filename}`];
        return body === undefined
          ? { content: '', color: null, contentHash: 'empty-hash', missing: true }
          : {
              content: body,
              color: null,
              contentHash: body === 'body' ? 'body-hash' : 'other-hash',
            };
      }
      if (command === 'list_notes') return Object.keys(files).map(listed);
      if (command === 'list_folders') return [];
      return undefined;
    });
  }

  it('follows an unedited note renamed elsewhere, keeping its tab and editor', async () => {
    await open(markdownToHtml('body'));
    disk({ 'notes/New.md': 'body' });

    await reconcileExternalNoteChange('notes/Old.md', () => ['notes/New.md']);

    const state = useNoteStore.getState();
    expect(state.openTabs).toHaveLength(1);
    expect(state.currentNote).toMatchObject({
      id: 'notes/New.md',
      title: 'New',
      readdressedFrom: 'notes/Old.md',
      content: markdownToHtml('body'),
    });
    expect(getLastPersistedMarkdown('New.md', false, false)).toBe('body');
    expect(pathChanges).toEqual(['begin notes/Old.md', 'commit notes/Old.md -> notes/New.md']);
    expect(useToastStore.getState().toasts).toEqual([
      expect.objectContaining({ type: 'success', message: expect.stringContaining('New') }),
    ]);
  });

  it('follows an edited note and hands its unsaved edit to the new name', async () => {
    await open('<p>my edits</p>');
    disk({ 'notes/New.md': 'body' });

    await reconcileExternalNoteChange('notes/Old.md', () => ['notes/New.md']);

    const state = useNoteStore.getState();
    expect(state.currentNote).toMatchObject({ id: 'notes/New.md', content: '<p>my edits</p>' });
    expect(pathChanges).toEqual(['begin notes/Old.md', 'commit notes/Old.md -> notes/New.md']);
    expect(state.externallyChanged.size).toBe(0);
  });

  it('closes an unedited tab when the new file holds different text', async () => {
    await open(markdownToHtml('body'));
    disk({ 'notes/New.md': 'something else' });

    await reconcileExternalNoteChange('notes/Old.md', () => ['notes/New.md']);

    expect(useNoteStore.getState().openTabs).toHaveLength(0);
    expect(pathChanges).toEqual([]);
  });

  it('keeps an edited tab and warns when the rename cannot be paired', async () => {
    await open('<p>my edits</p>');
    disk({ 'notes/New.md': 'something else' });

    await reconcileExternalNoteChange('notes/Old.md', () => ['notes/New.md']);

    expect(useNoteStore.getState().currentNote).toMatchObject({
      id: 'notes/Old.md',
      content: '<p>my edits</p>',
    });
    expect(useToastStore.getState().toasts).toEqual([expect.objectContaining({ type: 'warning' })]);
  });

  it('follows a rename whose new name reaches a later watcher batch', async () => {
    await open(markdownToHtml('body'));
    disk({ 'notes/New.md': 'body' });
    const read = invokeMock.getMockImplementation();
    invokeMock.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
      if (command === 'find_renamed_note') {
        return args?.filename === 'Old.md' && args?.contentHash === 'body-hash' ? 'New.md' : null;
      }
      return read?.(command, args);
    });

    await reconcileExternalNoteChange('notes/Old.md', () => []);

    expect(useNoteStore.getState().currentNote).toMatchObject({ id: 'notes/New.md' });
    expect(pathChanges).toEqual(['begin notes/Old.md', 'commit notes/Old.md -> notes/New.md']);
  });

  it('pairs nothing when two new notes hold the same text', async () => {
    await open(markdownToHtml('body'));
    disk({ 'notes/New.md': 'body', 'notes/Copy.md': 'body' });

    await reconcileExternalNoteChange('notes/Old.md', () => ['notes/New.md', 'notes/Copy.md']);

    expect(useNoteStore.getState().openTabs).toHaveLength(0);
  });

  it('pairs a vanished note with a new one from the same watcher batch only', async () => {
    await open(markdownToHtml('body'));
    disk({ 'notes/New.md': 'body', 'notes/Older.md': 'body' });
    useNoteStore.setState({
      notes: [listed('notes/Old.md'), listed('notes/Older.md')] as never,
    });
    const { unmount } = renderHook(() => useForgeWatcher());
    await waitFor(() => expect(eventHandlers.has('forge:changed')).toBe(true));
    const fire = (relPath: string, batch: number) =>
      eventHandlers.get('forge:changed')?.({ payload: { kind: 'modified', relPath, batch } });

    fire('notes/Older.md', 3);
    fire('notes/New.md', 4);
    fire('notes/Old.md', 4);

    await waitFor(() => expect(useNoteStore.getState().currentNote?.id).toBe('notes/New.md'));
    unmount();
  });

  it('follows a rename found when the app returns on a phone', async () => {
    const agent = Object.getOwnPropertyDescriptor(window.navigator, 'userAgent');
    Object.defineProperty(window.navigator, 'userAgent', { value: 'iPhone', configurable: true });
    await open(markdownToHtml('body'));
    disk({ 'notes/New.md': 'body' });
    const { unmount } = renderHook(() => useForgeWatcher());
    await waitFor(() => expect(eventHandlers.has('forge:changed')).toBe(true));

    Object.defineProperty(document, 'visibilityState', { value: 'visible', configurable: true });
    document.dispatchEvent(new Event('visibilitychange'));

    await waitFor(() => expect(useNoteStore.getState().currentNote?.id).toBe('notes/New.md'));
    expect(invokeMock).toHaveBeenCalledWith('reconcile_forge_indexes');
    unmount();
    if (agent) Object.defineProperty(window.navigator, 'userAgent', agent);
    else delete (window.navigator as { userAgent?: string }).userAgent;
  });
});

describe('Forge root switching transaction', () => {
  it('flushes before changing roots and leaves rehydration to the reload', async () => {
    const events: string[] = [];
    const flush = vi.fn(async () => {
      events.push('flush');
    });
    const unregisterFlush = registerAutosaveFlush(flush);
    const unregisterProbe = registerAutosavePendingProbe(() => null);
    const reload = vi.fn();
    invokeMock.mockImplementation(async (command: string) => {
      events.push(command);
      if (command === 'set_forges_root') return '/new/Forges';
      if (command === 'list_forges') return [];
      if (command === 'get_forges_root_path') return '/new/Forges';
      return undefined;
    });
    vi.stubGlobal('window', { location: { reload } });

    let resolved: string | undefined;
    try {
      resolved = await useForgeStore.getState().setForgesRoot('/new/Forges');
    } finally {
      vi.unstubAllGlobals();
      unregisterProbe();
      unregisterFlush();
    }

    expect(resolved).toBe('/new/Forges');
    expect(events).toEqual(['flush', 'set_forges_root']);
    expect(reload).toHaveBeenCalledTimes(1);
  });
});

describe('useForgeWatcher', () => {
  it('marks the changed note for a fresh tag read', async () => {
    const { unmount } = renderHook(() => useForgeWatcher());
    await waitFor(() => expect(eventHandlers.has('forge:changed')).toBe(true));

    eventHandlers.get('forge:changed')?.({
      payload: { kind: 'modified', relPath: 'notes/plan.md' },
    });

    expect(takeNoteTagsStale('notes/plan.md')).toBe(true);
    expect(takeNoteTagsStale('notes/plan.md')).toBe(false);
    unmount();
  });
});

describe('iCloud live sync', () => {
  const NOT_DOWNLOADED = "This note is in iCloud and hasn't downloaded to this device yet.";
  const standaloneTab = (content: string): Note => ({
    ...dailyTab(content),
    id: 'notes/shopping.md',
    title: 'shopping',
    isDaily: false,
    date: undefined,
  });

  async function openClean(tab: Note, filename: string, isDaily = false, isWeekly = false) {
    invokeMock.mockResolvedValueOnce({ content: 'old body', color: null, contentHash: 'old' });
    await readNoteWithMeta(filename, isDaily, isWeekly);
    useNoteStore.setState({ openTabs: [tab], activeTabId: tab.id, currentNote: tab });
  }

  const reads = () => invokeMock.mock.calls.filter(([command]) => command === 'read_note');

  beforeEach(() => {
    registerAutosavePendingProbe(() => null);
    useForgeStore.setState({ forges: [] });
  });

  it('reloads a daily or weekly copy, which has no calendar date, by its path', async () => {
    const copy: Note = {
      ...dailyTab(markdownToHtml('old body')),
      id: 'daily/2026-09-27 (copy).md',
      date: undefined,
    };
    await openClean(copy, '2026-09-27 (copy).md', true);
    invokeMock.mockResolvedValueOnce({ content: 'new body', color: null, contentHash: 'new' });
    invokeMock.mockResolvedValueOnce(null);

    await reconcileExternalNoteChange('daily/2026-09-27 (copy).md');

    expect(useNoteStore.getState().currentNote?.content).toContain('new body');
  });

  it('says a synced Forge note was updated from another device', async () => {
    useForgeStore.setState({
      forges: [{ name: 'iCloud', path: '/cloud', isActive: true, isSynced: true }],
    });
    await openClean(standaloneTab(markdownToHtml('old body')), 'shopping.md');
    invokeMock.mockResolvedValueOnce({ content: 'new body', color: null, contentHash: 'new' });
    invokeMock.mockResolvedValueOnce(null);

    await reconcileExternalNoteChange('notes/shopping.md');

    expect(useNoteStore.getState().currentNote?.content).toContain('new body');
    expect(useToastStore.getState().toasts[0]).toMatchObject({
      type: 'success',
      message: 'Updated from another device',
    });
  });

  it('asks iCloud for an open, unedited note whose newest version is not on the device', async () => {
    await openClean(standaloneTab(markdownToHtml('old body')), 'shopping.md');
    invokeMock.mockRejectedValueOnce(new Error(NOT_DOWNLOADED));
    invokeMock.mockResolvedValueOnce({ downloaded: false, error: null });

    await reconcileExternalNoteChange('notes/shopping.md');

    expect(invokeMock).toHaveBeenLastCalledWith('icloud_download_note', {
      filename: 'shopping.md',
      isDaily: false,
      isWeekly: false,
    });
    const state = useNoteStore.getState();
    expect(state.currentNote?.content).toContain('old body');
    expect(state.externallyChanged.size).toBe(0);
  });

  it('re-reads the open note when the app comes back, at most once a second', async () => {
    await openClean(standaloneTab(markdownToHtml('old body')), 'shopping.md');
    const { unmount } = renderHook(() => useForgeWatcher());
    await waitFor(() => expect(eventHandlers.has('icloud:changed')).toBe(true));
    invokeMock.mockResolvedValueOnce({ content: 'new body', color: null, contentHash: 'new' });
    invokeMock.mockResolvedValue(null);

    Object.defineProperty(document, 'visibilityState', { value: 'visible', configurable: true });
    document.dispatchEvent(new Event('visibilitychange'));
    window.dispatchEvent(new Event('focus'));

    await waitFor(() => expect(useNoteStore.getState().currentNote?.content).toContain('new body'));
    expect(reads()).toHaveLength(2);
    unmount();
  });

  it('reloads the note list on return on a phone, where nothing watches the Forge', async () => {
    const agent = Object.getOwnPropertyDescriptor(window.navigator, 'userAgent');
    Object.defineProperty(window.navigator, 'userAgent', { value: 'iPhone', configurable: true });
    useForgeStore.setState({ forges: [] });
    const added = {
      name: 'From Mac.md',
      path: 'notes/From Mac.md',
      isDaily: false,
      isWeekly: false,
      isLocked: false,
    };
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'list_notes') return [added];
      if (command === 'list_folders') return [];
      return null;
    });
    const { unmount } = renderHook(() => useForgeWatcher());
    await waitFor(() => expect(eventHandlers.has('forge:changed')).toBe(true));

    Object.defineProperty(document, 'visibilityState', { value: 'visible', configurable: true });
    document.dispatchEvent(new Event('visibilitychange'));

    await waitFor(() => expect(useNoteStore.getState().notes).toEqual([added]));
    unmount();
    if (agent) Object.defineProperty(window.navigator, 'userAgent', agent);
    else delete (window.navigator as { userAgent?: string }).userAgent;
  });

  it('flags rather than reloads an edited note on return when the disk changed', async () => {
    await openClean(standaloneTab(markdownToHtml('my edit')), 'shopping.md');
    const { unmount } = renderHook(() => useForgeWatcher());
    await waitFor(() => expect(eventHandlers.has('icloud:changed')).toBe(true));
    invokeMock.mockResolvedValueOnce({ content: 'new body', color: null, contentHash: 'new' });
    invokeMock.mockResolvedValue(null);

    Object.defineProperty(document, 'visibilityState', { value: 'visible', configurable: true });
    window.dispatchEvent(new Event('focus'));

    await waitFor(() =>
      expect(useNoteStore.getState().externallyChanged.has('notes/shopping.md')).toBe(true)
    );
    expect(useNoteStore.getState().currentNote?.content).toContain('my edit');
    unmount();
  });

  it('refreshes only the changed notes’ colors, and rescans after a folder event', async () => {
    useNoteColorsStore.setState({ colors: { 'notes/other.md': 'mint' } });
    const { unmount } = renderHook(() => useForgeWatcher());
    await waitFor(() => expect(eventHandlers.has('forge:changed')).toBe(true));
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'get_note_colors')
        return { 'notes/plan.md': 'honey', 'daily/2026-09-01.md': null };
      if (command === 'get_all_note_colors') return { 'notes/Moved/plan.md': 'honey' };
      return [];
    });
    const fire = (relPath: string) =>
      eventHandlers.get('forge:changed')?.({ payload: { kind: 'modified', relPath } });

    fire('notes/plan.md');
    fire('daily/2026-09-01.md');
    fire('templates/t.json');
    await waitFor(() =>
      expect(useNoteColorsStore.getState().colors).toEqual({
        'notes/other.md': 'mint',
        'notes/plan.md': 'honey',
      })
    );
    const named = (command: string) => invokeMock.mock.calls.filter(([name]) => name === command);
    expect(named('get_note_colors')).toEqual([
      ['get_note_colors', { paths: ['notes/plan.md', 'daily/2026-09-01.md'] }],
    ]);
    expect(named('get_all_note_colors')).toHaveLength(0);

    fire('notes/Moved');
    await waitFor(() => expect(named('get_all_note_colors')).toHaveLength(1));
    await waitFor(() =>
      expect(useNoteColorsStore.getState().colors).toEqual({ 'notes/Moved/plan.md': 'honey' })
    );
    unmount();
  });

  it('asks iCloud again for an open note it evicted, but not for a failed download', async () => {
    const tab = standaloneTab(markdownToHtml('old body'));
    useNoteStore.setState({ openTabs: [tab], activeTabId: tab.id, currentNote: tab });
    invokeMock.mockResolvedValue({ downloaded: false, error: null });

    await applyCloudChange({
      refreshList: true,
      initial: false,
      items: [
        { path: 'notes/shopping.md', downloaded: false, error: null },
        { path: 'notes/closed.md', downloaded: false, error: null },
      ],
    });
    await applyCloudChange({
      refreshList: false,
      initial: false,
      items: [{ path: 'notes/shopping.md', downloaded: false, error: 'offline' }],
    });

    const downloads = invokeMock.mock.calls.filter(
      ([command]) => command === 'icloud_download_note'
    );
    expect(downloads).toEqual([
      ['icloud_download_note', { filename: 'shopping.md', isDaily: false, isWeekly: false }],
    ]);
  });
});

describe('focus re-check and the app’s own saves', () => {
  const NOT_DOWNLOADED = "This note is in iCloud and hasn't downloaded to this device yet.";
  const tab = (markdown: string): Note => ({
    ...dailyTab(markdownToHtml(markdown)),
    id: 'notes/race.md',
    title: 'race',
    isDaily: false,
    date: undefined,
  });

  beforeEach(() => {
    registerAutosavePendingProbe(() => null);
    useForgeStore.setState({ forges: [] });
  });

  it.each([
    ['daily/2026-07-31.md', '2026-07-31.md', true, false],
    ['weekly/2026-W31.md', '2026-W31.md', false, true],
  ])(
    'stays quiet on return after %s was emptied, which deletes it',
    async (id, filename, isDaily, isWeekly) => {
      invokeMock.mockResolvedValueOnce({ content: 'A', color: null, contentHash: 'a' });
      await readNoteWithMeta(filename, isDaily, isWeekly);
      const emptied: Note = {
        ...dailyTab(''),
        id,
        isDaily,
        isWeekly,
        date: isDaily ? '2026-07-31' : undefined,
        week: isWeekly ? '2026-W31' : undefined,
      };
      useNoteStore.setState({ openTabs: [emptied], activeTabId: id, currentNote: emptied });
      invokeMock.mockResolvedValueOnce(undefined);
      await deleteNote(filename, isDaily, isWeekly, { guarded: true });

      invokeMock.mockImplementation(async (command: string) => {
        if (command === 'read_note') {
          return { content: '', color: null, contentHash: 'empty', missing: true };
        }
        if (command === 'list_notes') return [];
        return null;
      });
      const { unmount } = renderHook(() => useForgeWatcher());
      await waitFor(() => expect(eventHandlers.has('icloud:changed')).toBe(true));
      Object.defineProperty(document, 'visibilityState', { value: 'visible', configurable: true });
      window.dispatchEvent(new Event('focus'));
      await waitFor(() =>
        expect(invokeMock.mock.calls.some(([command]) => command === 'list_notes')).toBe(true)
      );
      await new Promise((resolve) => setTimeout(resolve, 20));

      expect(useToastStore.getState().toasts).toEqual([]);
      expect(useNoteStore.getState().externallyChanged.size).toBe(0);
      expect(useNoteStore.getState().openTabs.map((open) => open.id)).toEqual([id]);
      unmount();
    }
  );

  async function openEdited() {
    invokeMock.mockResolvedValueOnce({ content: 'A', color: null, contentHash: 'a' });
    await readNoteWithMeta('race.md', false, false);
    const edited = tab('B');
    useNoteStore.setState({ openTabs: [edited], activeTabId: edited.id, currentNote: edited });
  }

  it('waits for an in-flight save of the note before the return-to-app read', async () => {
    await openEdited();
    let finishWrite: (value: unknown) => void = () => {};
    invokeMock.mockImplementation((command: string) => {
      if (command === 'write_note') return new Promise((resolve) => (finishWrite = resolve));
      if (command === 'read_note')
        return Promise.resolve({ content: 'B', color: null, contentHash: 'b' });
      return Promise.resolve(null);
    });
    const saving = writeNote('race.md', 'B', false);
    const { unmount } = renderHook(() => useForgeWatcher());
    await waitFor(() => expect(eventHandlers.has('icloud:changed')).toBe(true));

    Object.defineProperty(document, 'visibilityState', { value: 'visible', configurable: true });
    window.dispatchEvent(new Event('focus'));
    await new Promise((resolve) => setTimeout(resolve, 20));
    finishWrite({ contentHash: 'b', conflictCopy: null });
    await saving;
    await new Promise((resolve) => setTimeout(resolve, 20));

    expect(useNoteStore.getState().externallyChanged.size).toBe(0);
    unmount();
  });

  it('does not call its own save that lands during attribution an external change', async () => {
    await openEdited();
    let finishAttribution: (value: unknown) => void = () => {};
    invokeMock.mockImplementation((command: string) => {
      if (command === 'read_note')
        return Promise.resolve({ content: 'B', color: null, contentHash: 'b' });
      if (command === 'take_agent_write')
        return new Promise((resolve) => (finishAttribution = resolve));
      if (command === 'write_note')
        return Promise.resolve({ contentHash: 'b', conflictCopy: null });
      return Promise.resolve(null);
    });

    const reconciling = reconcileExternalNoteChange('notes/race.md');
    await new Promise((resolve) => setTimeout(resolve, 10));
    await writeNote('race.md', 'B', false);
    finishAttribution(null);
    await reconciling;

    expect(useNoteStore.getState().externallyChanged.size).toBe(0);
  });

  it('asks iCloud for an edited note that is not downloaded instead of calling it changed', async () => {
    await openEdited();
    invokeMock.mockImplementation((command: string) =>
      command === 'read_note'
        ? Promise.reject(new Error(NOT_DOWNLOADED))
        : Promise.resolve({ downloaded: false, error: null })
    );

    await reconcileExternalNoteChange('notes/race.md');

    expect(useNoteStore.getState().externallyChanged.size).toBe(0);
    expect(invokeMock).toHaveBeenCalledWith('icloud_download_note', {
      filename: 'race.md',
      isDaily: false,
      isWeekly: false,
    });
    expect(useNoteStore.getState().currentNote?.content).toContain('B');
  });
});

describe('a Forge in a folder picked from Files', () => {
  const FOLDER_ID = 'folder:0123456789abcdef/Work';

  beforeEach(async () => {
    const { rememberActiveForge } = await import('@/lib/forgeStorage');
    rememberActiveForge(FOLDER_ID);
    useForgeStore.setState({ active: FOLDER_ID } as never);
    return () => rememberActiveForge(null);
  });

  it('re-reads the open note every few seconds, since another app may write without telling', async () => {
    const intervals: Array<{ run: () => void; ms: number }> = [];
    const realSetInterval = window.setInterval.bind(window);
    const spy = vi.spyOn(window, 'setInterval').mockImplementation(((
      run: () => void,
      ms: number
    ) => {
      if (ms !== 3000) return realSetInterval(run, ms);
      intervals.push({ run, ms });
      return 1;
    }) as never);
    const tab: Note = {
      ...dailyTab(markdownToHtml('old body')),
      id: 'notes/plan.md',
      isDaily: false,
      date: undefined,
    };
    invokeMock.mockResolvedValueOnce({ content: 'old body', color: null, contentHash: 'old' });
    await readNoteWithMeta('plan.md', false, false);
    useNoteStore.setState({ openTabs: [tab], activeTabId: tab.id, currentNote: tab });
    const { unmount } = renderHook(() => useForgeWatcher());
    await waitFor(() => expect(eventHandlers.has('folder:unavailable')).toBe(true));
    invokeMock.mockResolvedValueOnce({ content: 'new body', color: null, contentHash: 'new' });
    invokeMock.mockResolvedValue(null);
    Object.defineProperty(document, 'visibilityState', { value: 'visible', configurable: true });

    const recheck = intervals.find((interval) => interval.ms === 3000);
    expect(recheck).toBeDefined();
    recheck?.run();
    await waitFor(() => expect(useNoteStore.getState().currentNote?.content).toContain('new body'));
    unmount();
    spy.mockRestore();
  });

  // The timer rechecks only the open note: re-listing and reconciling the
  // indexes every few seconds would stat every note in the folder.
  it('leaves the note list and indexes to the return to the app on a phone', async () => {
    const agent = Object.getOwnPropertyDescriptor(window.navigator, 'userAgent');
    Object.defineProperty(window.navigator, 'userAgent', { value: 'iPhone', configurable: true });
    const intervals: Array<() => void> = [];
    const realSetInterval = window.setInterval.bind(window);
    const spy = vi.spyOn(window, 'setInterval').mockImplementation(((
      run: () => void,
      ms: number
    ) => {
      if (ms !== 3000) return realSetInterval(run, ms);
      intervals.push(run);
      return 1;
    }) as never);
    const tab: Note = {
      ...dailyTab(markdownToHtml('body')),
      id: 'notes/plan.md',
      isDaily: false,
      date: undefined,
    };
    invokeMock.mockResolvedValueOnce({ content: 'body', color: null, contentHash: 'h' });
    await readNoteWithMeta('plan.md', false, false);
    useNoteStore.setState({ openTabs: [tab], activeTabId: tab.id, currentNote: tab });
    const { unmount } = renderHook(() => useForgeWatcher());
    await waitFor(() => expect(eventHandlers.has('folder:unavailable')).toBe(true));
    invokeMock.mockResolvedValue(null);
    Object.defineProperty(document, 'visibilityState', { value: 'visible', configurable: true });

    intervals[0]?.();
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(invokeMock).not.toHaveBeenCalledWith('reconcile_forge_indexes');

    vi.spyOn(Date, 'now').mockReturnValue(Date.now() + 5000);
    document.dispatchEvent(new Event('visibilitychange'));
    await waitFor(() => expect(invokeMock).toHaveBeenCalledWith('reconcile_forge_indexes'));

    vi.mocked(Date.now).mockRestore();
    unmount();
    spy.mockRestore();
    if (agent) Object.defineProperty(window.navigator, 'userAgent', agent);
    else delete (window.navigator as { userAgent?: string }).userAgent;
  });

  // Seen in the simulator: a folder deleted by another app turned an edited
  // note's re-read into "This note changed on disk" with Use disk version.
  it('does not call an edited note changed on disk when its folder is gone', async () => {
    const tab: Note = {
      ...dailyTab(markdownToHtml('my edit')),
      id: 'notes/plan.md',
      isDaily: false,
      date: undefined,
    };
    invokeMock.mockResolvedValueOnce({ content: 'old body', color: null, contentHash: 'old' });
    await readNoteWithMeta('plan.md', false, false);
    useNoteStore.setState({ openTabs: [tab], activeTabId: tab.id, currentNote: tab });
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'read_note') {
        throw new Error(
          'The folder “Work” isn’t available. It may have been moved, renamed or deleted, or the app or drive that holds it is gone. Choose it again, or open another Forge.'
        );
      }
      return null;
    });

    await reconcileExternalNoteChange('notes/plan.md');

    expect(useNoteStore.getState().externallyChanged.size).toBe(0);
    expect(useNoteStore.getState().currentNote?.content).toContain('my edit');
  });

  // Another app deleting the folder never reaches the presenter; the re-check does.
  it('says once when the re-check finds the folder gone, and keeps the note open', async () => {
    const intervals: Array<() => void> = [];
    const realSetInterval = window.setInterval.bind(window);
    const spy = vi.spyOn(window, 'setInterval').mockImplementation(((
      run: () => void,
      ms: number
    ) => {
      if (ms !== 3000) return realSetInterval(run, ms);
      intervals.push(run);
      return 1;
    }) as never);
    const tab: Note = {
      ...dailyTab(markdownToHtml('old body')),
      id: 'notes/plan.md',
      isDaily: false,
      date: undefined,
    };
    invokeMock.mockResolvedValueOnce({ content: 'old body', color: null, contentHash: 'old' });
    await readNoteWithMeta('plan.md', false, false);
    useNoteStore.setState({ openTabs: [tab], activeTabId: tab.id, currentNote: tab });
    const { unmount } = renderHook(() => useForgeWatcher());
    await waitFor(() => expect(eventHandlers.has('folder:unavailable')).toBe(true));
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'read_note') {
        throw new Error(
          'The folder “Work” isn’t available. It may have been moved, renamed or deleted.'
        );
      }
      return null;
    });
    Object.defineProperty(document, 'visibilityState', { value: 'visible', configurable: true });

    intervals[0]?.();
    await waitFor(() => expect(useToastStore.getState().toasts).toHaveLength(1));
    const now = Date.now();
    vi.spyOn(Date, 'now').mockReturnValue(now + 5000);
    intervals[0]?.();
    await new Promise((resolve) => setTimeout(resolve, 20));

    const toasts = useToastStore.getState().toasts;
    expect(toasts).toHaveLength(1);
    expect(toasts[0].type).toBe('error');
    expect(toasts[0].actions?.map((action) => action.label)).toEqual(['Choose again']);
    expect(useNoteStore.getState().currentNote?.id).toBe('notes/plan.md');
    vi.mocked(Date.now).mockRestore();
    unmount();
    spy.mockRestore();
  });

  const captureFolderTimers = () => {
    const timers = new Map<number, () => void>();
    let next = 1000;
    const realSetInterval = window.setInterval.bind(window);
    const realClearInterval = window.clearInterval.bind(window);
    const set = vi.spyOn(window, 'setInterval').mockImplementation(((
      run: () => void,
      ms: number
    ) => {
      if (ms !== 3000) return realSetInterval(run, ms);
      next += 1;
      timers.set(next, run);
      return next;
    }) as never);
    const clear = vi.spyOn(window, 'clearInterval').mockImplementation(((id: number) => {
      if (!timers.delete(id)) realClearInterval(id);
    }) as never);
    onTestFinished(() => {
      set.mockRestore();
      clear.mockRestore();
      vi.mocked(Date.now).mockRestore?.();
    });
    return timers;
  };

  // Seen in Node: on the first session the cached name still said Default
  // when the hook mounted, and the folder Forge confirmed later got no timer.
  it('starts re-reading once the folder Forge is confirmed, and stops when it is not', async () => {
    const { rememberActiveForge } = await import('@/lib/forgeStorage');
    rememberActiveForge('Default');
    useForgeStore.setState({ active: null } as never);
    const timers = captureFolderTimers();
    const { unmount } = renderHook(() => useForgeWatcher());
    await waitFor(() => expect(eventHandlers.has('folder:unavailable')).toBe(true));
    expect(timers.size).toBe(0);

    act(() => useForgeStore.setState({ active: FOLDER_ID } as never));
    expect(timers.size).toBe(1);
    act(() => useForgeStore.setState({ active: FOLDER_ID } as never));
    expect(timers.size).toBe(1);

    act(() => useForgeStore.setState({ active: 'Default' } as never));
    expect(timers.size).toBe(0);
    unmount();
  });

  // Seen in the simulator: on iPhone only the sidebar loaded the Forge list,
  // so the confirmed folder Forge, and with it the timer, waited for it.
  it('loads the Forge list itself when no Forge is confirmed yet', async () => {
    useForgeStore.setState({ active: null } as never);
    const timers = captureFolderTimers();
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'list_forges') {
        return [{ id: FOLDER_ID, name: 'Work', path: 'Work', isActive: true }];
      }
      if (command === 'get_forges_root_path') return '/forges';
      return null;
    });
    const { unmount } = renderHook(() => useForgeWatcher());

    await waitFor(() => expect(timers.size).toBe(1));
    expect(useForgeStore.getState().active).toBe(FOLDER_ID);
    unmount();
  });

  it('waits for one re-read of a note to finish before starting another', async () => {
    const timers = captureFolderTimers();
    const tab: Note = {
      ...dailyTab(markdownToHtml('body')),
      id: 'notes/plan.md',
      isDaily: false,
      date: undefined,
    };
    invokeMock.mockResolvedValueOnce({ content: 'body', color: null, contentHash: 'h' });
    await readNoteWithMeta('plan.md', false, false);
    useNoteStore.setState({ openTabs: [tab], activeTabId: tab.id, currentNote: tab });
    const { unmount } = renderHook(() => useForgeWatcher());
    await waitFor(() => expect(eventHandlers.has('folder:unavailable')).toBe(true));
    let finish: (value: unknown) => void = () => {};
    invokeMock.mockImplementation((command: string) =>
      command === 'read_note' ? new Promise((resolve) => (finish = resolve)) : Promise.resolve(null)
    );
    Object.defineProperty(document, 'visibilityState', { value: 'visible', configurable: true });
    const readCount = () =>
      invokeMock.mock.calls.filter(([command]) => command === 'read_note').length;
    const before = readCount();
    const reads = () => readCount() - before;
    const tick = [...timers.values()][0];

    const start = Date.now();
    tick();
    await waitFor(() => expect(reads()).toBe(1));
    vi.spyOn(Date, 'now').mockReturnValue(start + 5000);
    tick();
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(reads()).toBe(1);

    finish({ content: 'body', color: null, contentHash: 'h' });
    await new Promise((resolve) => setTimeout(resolve, 20));
    vi.mocked(Date.now).mockReturnValue(start + 10000);
    tick();
    await waitFor(() => expect(reads()).toBe(2));
    vi.mocked(Date.now).mockRestore();
    unmount();
  });

  it('says when the folder goes away and offers to choose it again, without closing the note', async () => {
    const pickFolderForge = vi.fn(async () => []);
    useForgeStore.setState({ pickFolderForge } as never);
    const tab = { ...dailyTab('<p>keep me</p>') };
    useNoteStore.setState({ currentNote: tab, openTabs: [tab] } as never);
    const { unmount } = renderHook(() => useForgeWatcher());
    await waitFor(() => expect(eventHandlers.has('folder:unavailable')).toBe(true));

    eventHandlers.get('folder:unavailable')?.({ payload: 'The folder “Work” isn’t available.' });

    const toast = useToastStore.getState().toasts[0];
    expect(toast.type).toBe('error');
    expect(toast.message).toContain('isn’t available');
    toast.actions?.find((action) => action.label === 'Choose again')?.onClick();
    expect(pickFolderForge).toHaveBeenCalledWith({
      action: 'replace',
      location: '0123456789abcdef',
    });
    expect(useNoteStore.getState().currentNote?.content).toContain('keep me');
    unmount();
  });
});
