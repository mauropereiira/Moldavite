import { fireEvent, render, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  useGraphStore,
  useNoteSelectionStore,
  useNoteStore,
  useOverlayStore,
  useQuickSwitcherStore,
  useSettingsStore,
  useTimelineStore,
} from '@/stores';
import type { Note } from '@/types';
import { ChromeShortcutHost } from './ChromeShortcutHost';
import { ConfirmDialog } from './ui/ConfirmDialog';
import { invoke } from '@tauri-apps/api/core';

beforeEach(() => {
  vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue(
    'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15'
  );
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe('ChromeShortcutHost modes', () => {
  beforeEach(() => {
    useSettingsStore.getState().resetToDefaults();
    useOverlayStore.setState({
      activeOverlay: null,
      isSidebarHidden: false,
      isRightPanelHidden: false,
    });
  });

  it('toggles the Index on the physical backslash key, whatever character the layout types there', () => {
    useSettingsStore.setState({ indexMode: 'overlay' });
    render(<ChromeShortcutHost />);

    fireEvent.keyDown(window, { key: '#', code: 'Backslash', metaKey: true });
    expect(useOverlayStore.getState().activeOverlay).toBe('index');

    fireEvent.keyDown(window, { key: '#', code: 'Backslash', metaKey: true });
    expect(useOverlayStore.getState().activeOverlay).toBeNull();
  });

  it('does nothing for Index and Agenda shortcuts when their modes are off', () => {
    useSettingsStore.setState({ indexMode: 'off', agendaMode: 'off' });
    render(<ChromeShortcutHost />);

    fireEvent.keyDown(window, { key: '\\', code: 'Backslash', metaKey: true });
    fireEvent.keyDown(window, {
      key: '«',
      code: 'Backslash',
      metaKey: true,
      altKey: true,
    });

    expect(useOverlayStore.getState()).toMatchObject({
      activeOverlay: null,
      isSidebarHidden: false,
      isRightPanelHidden: false,
    });
  });

  const agendaShortcut = () =>
    fireEvent.keyDown(window, {
      key: '«',
      code: 'Backslash',
      metaKey: true,
      altKey: true,
    });

  it('uses the selected overlay and pinned forms', () => {
    useSettingsStore.setState({ indexMode: 'overlay', agendaMode: 'pinned' });
    render(<ChromeShortcutHost />);

    fireEvent.keyDown(window, { key: '\\', code: 'Backslash', metaKey: true });
    expect(useOverlayStore.getState().activeOverlay).toBe('index');

    // The Index overlay covers the pinned Agenda column, so the first Agenda
    // press means "show me the Agenda": dismiss the overlay, keep the column.
    agendaShortcut();
    expect(useOverlayStore.getState()).toMatchObject({
      activeOverlay: null,
      isRightPanelHidden: false,
    });

    // With nothing covering it, the pinned form toggles the column itself.
    agendaShortcut();
    expect(useOverlayStore.getState()).toMatchObject({
      activeOverlay: null,
      isRightPanelHidden: true,
    });
  });
});

describe('ChromeShortcutHost surfaces', () => {
  beforeEach(() => {
    useSettingsStore.getState().resetToDefaults();
    useOverlayStore.setState({
      activeOverlay: null,
      isSidebarHidden: false,
      isRightPanelHidden: false,
    });
    useNoteStore.setState({ openTabs: [], activeTabId: null, currentNote: null });
    useNoteSelectionStore.getState().clear();
  });

  const escape = () => fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });

  const note: Note = {
    id: 'note-1',
    title: 'Note',
    content: '',
    createdAt: new Date(0),
    updatedAt: new Date(0),
    isDaily: false,
    isWeekly: false,
  };

  const openNote = () =>
    useNoteStore.setState({ openTabs: [note], activeTabId: note.id, currentNote: note });

  /** Escape with nothing focused, which is what the browser targets at body. */
  const escapeFromNote = (init: { shiftKey?: boolean } = {}) =>
    fireEvent.keyDown(document.body, { key: 'Escape', code: 'Escape', ...init });

  const surfaces = [
    { name: 'index', open: () => useOverlayStore.getState().openIndex(false) },
    { name: 'agenda', open: () => useOverlayStore.getState().openAgenda(false) },
    { name: 'graph', open: () => useGraphStore.getState().open() },
    { name: 'timeline', open: () => useTimelineStore.getState().open() },
    { name: 'search', open: () => useQuickSwitcherStore.getState().open() },
  ];

  it.each(surfaces)('closes the active $name surface on Escape', ({ open }) => {
    render(<ChromeShortcutHost />);

    open();
    escape();

    expect(useOverlayStore.getState().activeOverlay).toBeNull();
    expect(useGraphStore.getState().isOpen).toBe(false);
    expect(useTimelineStore.getState().isOpen).toBe(false);
    expect(useQuickSwitcherStore.getState().isOpen).toBe(false);
  });

  it('leaves Escape to a dialog open over the active surface', () => {
    render(<ChromeShortcutHost />);
    useOverlayStore.getState().openAgenda(false);
    const onCancel = vi.fn();
    render(
      <ConfirmDialog title="Confirm" message="Sure?" onConfirm={vi.fn()} onCancel={onCancel} />
    );

    escape();

    expect(onCancel).toHaveBeenCalledTimes(1);
    expect(useOverlayStore.getState().activeOverlay).toBe('agenda');
  });

  it('closes the open note on Escape, not the note under an active surface', () => {
    render(<ChromeShortcutHost />);
    openNote();

    // An overlay owns Escape first: the note survives.
    useOverlayStore.getState().openIndex(false);
    escapeFromNote();
    expect(useNoteStore.getState().activeTabId).toBe('note-1');

    escapeFromNote();
    expect(useNoteStore.getState().activeTabId).toBeNull();
    expect(useNoteStore.getState().currentNote).toBeNull();
  });

  it('leaves the note alone while anything else wants Escape', () => {
    render(<ChromeShortcutHost />);

    const cases: Array<[string, () => () => void]> = [
      [
        'a dialog is on screen',
        () => {
          const dialog = document.createElement('div');
          dialog.setAttribute('role', 'dialog');
          document.body.appendChild(dialog);
          return () => dialog.remove();
        },
      ],
      [
        'a bulk selection is waiting to be cleared',
        () => {
          useNoteSelectionStore.getState().replace(['note-1']);
          return () => useNoteSelectionStore.getState().clear();
        },
      ],
    ];

    for (const [, setup] of cases) {
      openNote();
      const teardown = setup();
      escapeFromNote();
      expect(useNoteStore.getState().activeTabId).toBe('note-1');
      teardown();
    }

    // Handled by something closer to the event — ProseMirror marks its own
    // suggestion menus this way.
    openNote();
    const claimEscape = (event: KeyboardEvent) => event.preventDefault();
    document.body.addEventListener('keydown', claimEscape);
    escapeFromNote();
    document.body.removeEventListener('keydown', claimEscape);
    expect(useNoteStore.getState().activeTabId).toBe('note-1');

    // A modifier means it is some other shortcut, not "leave the note".
    escapeFromNote({ shiftKey: true });
    expect(useNoteStore.getState().activeTabId).toBe('note-1');
  });

  it('toggles Search and Graph from the keyboard like their rail buttons', () => {
    render(<ChromeShortcutHost />);

    fireEvent.keyDown(window, { key: 'p', code: 'KeyP', metaKey: true });
    expect(useQuickSwitcherStore.getState().isOpen).toBe(true);

    fireEvent.keyDown(window, { key: 'G', code: 'KeyG', metaKey: true, shiftKey: true });
    expect(useGraphStore.getState().isOpen).toBe(true);
    expect(useQuickSwitcherStore.getState().isOpen).toBe(false);

    fireEvent.keyDown(window, { key: 'G', code: 'KeyG', metaKey: true, shiftKey: true });
    expect(useGraphStore.getState().isOpen).toBe(false);

    fireEvent.keyDown(window, { key: 'p', code: 'KeyP', metaKey: true });
    fireEvent.keyDown(window, { key: 'p', code: 'KeyP', metaKey: true });
    expect(useQuickSwitcherStore.getState().isOpen).toBe(false);
  });
});

describe('ChromeShortcutHost on a Mac', () => {
  beforeEach(() => {
    useSettingsStore.getState().resetToDefaults();
    useOverlayStore.setState({ activeOverlay: null, isSidebarHidden: false });
    useQuickSwitcherStore.setState({ isOpen: false });
    useGraphStore.setState({ isOpen: false });
  });

  it('ignores Ctrl in place of ⌘', () => {
    render(<ChromeShortcutHost />);

    fireEvent.keyDown(window, { key: 'p', code: 'KeyP', ctrlKey: true });
    fireEvent.keyDown(window, { key: 'G', code: 'KeyG', ctrlKey: true, shiftKey: true });
    fireEvent.keyDown(window, { key: '\\', code: 'Backslash', ctrlKey: true });

    expect(useQuickSwitcherStore.getState().isOpen).toBe(false);
    expect(useGraphStore.getState().isOpen).toBe(false);
    expect(useOverlayStore.getState().activeOverlay).toBeNull();
  });
});

describe('ChromeShortcutHost with ⌥ held', () => {
  beforeEach(() => {
    useSettingsStore.getState().resetToDefaults();
    useOverlayStore.setState({ activeOverlay: null, isSidebarHidden: false });
    useQuickSwitcherStore.setState({ isOpen: false });
    useGraphStore.setState({ isOpen: false });
  });

  it('does not open Search or Graph for a chord that adds ⌥', () => {
    render(<ChromeShortcutHost />);

    fireEvent.keyDown(window, { key: 'p', code: 'KeyP', metaKey: true, altKey: true });
    fireEvent.keyDown(window, {
      key: 'G',
      code: 'KeyG',
      metaKey: true,
      altKey: true,
      shiftKey: true,
    });

    expect(useQuickSwitcherStore.getState().isOpen).toBe(false);
    expect(useGraphStore.getState().isOpen).toBe(false);

    fireEvent.keyDown(window, { key: 'G', code: 'KeyG', metaKey: true, shiftKey: true });
    expect(useGraphStore.getState().isOpen).toBe(true);
  });
});

describe('Timeline application shortcuts', () => {
  beforeEach(() => {
    useSettingsStore.setState({ isSettingsOpen: false });
    useNoteStore.setState({ notes: [], openTabs: [], activeTabId: null, currentNote: null });
    useTimelineStore.getState().open();
    vi.mocked(invoke)
      .mockReset()
      .mockImplementation(async (command) => {
        if (command === 'create_note') return 'Untitled.md';
        if (command === 'read_note') return { content: '', color: null, contentHash: 'h' };
        return undefined;
      });
  });

  it.each(['Mac', 'Windows'])(
    'opens Settings over Timeline with the %s primary modifier',
    (platform) => {
      vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue(
        platform === 'Mac' ? 'Macintosh' : 'Windows'
      );
      render(<ChromeShortcutHost />);
      const modifiers = platform === 'Mac' ? { metaKey: true } : { ctrlKey: true };
      fireEvent.keyDown(window, { key: ',', ...modifiers, altKey: true });
      expect(useSettingsStore.getState().isSettingsOpen).toBe(false);
      fireEvent.keyDown(window, { key: ',', ...modifiers });
      expect(useSettingsStore.getState().isSettingsOpen).toBe(true);
    }
  );

  it.each(['Mac', 'Windows'])(
    'creates one note and leaves Timeline with the %s primary modifier',
    async (platform) => {
      vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue(
        platform === 'Mac' ? 'Macintosh' : 'Windows'
      );
      render(<ChromeShortcutHost />);
      const modifiers = platform === 'Mac' ? { metaKey: true } : { ctrlKey: true };
      fireEvent.keyDown(window, { key: 'n', ...modifiers, altKey: true });
      expect(invoke).not.toHaveBeenCalledWith('create_note', expect.anything());
      fireEvent.keyDown(window, { key: 'n', ...modifiers });
      await waitFor(() =>
        expect(useNoteStore.getState().currentNote?.id).toBe('notes/Untitled.md')
      );
      expect(
        vi.mocked(invoke).mock.calls.filter(([command]) => command === 'create_note')
      ).toHaveLength(1);
      expect(useTimelineStore.getState().isOpen).toBe(false);
    }
  );
});
