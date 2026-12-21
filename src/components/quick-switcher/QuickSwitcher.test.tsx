import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { NoteFile } from '@/types';
import { useNoteStore } from '@/stores/noteStore';
import { useQuickSwitcherStore } from '@/stores/quickSwitcherStore';
import { useSettingsStore } from '@/stores/settingsStore';
import { isMobilePlatform } from '@/lib/platform';
import { holdKeyboard } from '@/lib/noteTitleFocus';
import { QuickSwitcher } from './QuickSwitcher';
import { ForgeSwitcher } from '@/components/sidebar/ForgeSwitcher';
import { useOverlayStore } from '@/stores/overlayStore';
import { useForgeStore } from '@/stores/forgeStore';

vi.mock('@/lib/platform', () => ({ isMobilePlatform: vi.fn(() => false) }));

const search = vi.hoisted(() => ({
  invoke: vi.fn(async (_command: string, _args: unknown) => [] as unknown[]),
}));

vi.mock('@/lib/ipc', () => ({ safeInvoke: search.invoke }));

const notesHarness = vi.hoisted(() => ({
  notes: null as NoteFile[] | null,
  loadNote: vi.fn().mockResolvedValue(undefined),
  createFromTemplate: vi.fn().mockResolvedValue(undefined),
  note: {
    name: 'Keyboard.md',
    path: 'notes/Keyboard.md',
    isDaily: false,
    isWeekly: false,
    isLocked: false,
  },
  groceries: {
    name: 'Groceries.md',
    path: 'notes/Groceries.md',
    isDaily: false,
    isWeekly: false,
    isLocked: false,
  },
}));

vi.mock('@/hooks/useNotes', () => ({
  useNotes: () => ({
    notes: notesHarness.notes ?? [notesHarness.note, notesHarness.groceries],
    loadNote: notesHarness.loadNote,
    loadDailyNote: vi.fn().mockResolvedValue(undefined),
    createNote: vi.fn().mockResolvedValue(undefined),
    createFromTemplate: notesHarness.createFromTemplate,
  }),
}));

describe('QuickSwitcher nested actions', () => {
  beforeEach(() => {
    notesHarness.loadNote.mockClear();
    useNoteStore.setState({ recentNoteIds: [notesHarness.note.path] });
    useQuickSwitcherStore.setState({
      isOpen: true,
      recentSearches: [],
      pinnedNoteIds: [],
    });
  });

  it('pins with Enter without opening the selected note', () => {
    render(<QuickSwitcher />);
    expect(screen.getByRole('dialog', { name: 'Quick switcher' })).toHaveAttribute(
      'aria-modal',
      'true'
    );
    const pin = screen.getAllByRole('button', { name: 'Pin note' })[0];
    expect(pin.parentElement?.tagName).not.toBe('BUTTON');

    // This is the browser's keyboard-button activation sequence. The keydown
    // bubbles before the button's synthesized click.
    fireEvent.keyDown(pin, { key: 'Enter' });
    fireEvent.click(pin);

    expect(notesHarness.loadNote).not.toHaveBeenCalled();
    expect(useQuickSwitcherStore.getState().pinnedNoteIds).toEqual([notesHarness.note.path]);
    expect(useQuickSwitcherStore.getState().isOpen).toBe(true);
  });
});

describe('QuickSwitcher close control', () => {
  beforeEach(() => {
    useQuickSwitcherStore.setState({ recentSearches: [], pinnedNoteIds: [] });
    // Through the surface coordinator, so that `close` has something to close.
    useQuickSwitcherStore.getState().open();
  });

  afterEach(() => {
    vi.mocked(isMobilePlatform).mockReturnValue(false);
  });

  // Every surface closes with the same ×; the key legend keeps only the keys
  // the × cannot stand in for.
  it('closes with the shared × on the desktop, with Esc in its tooltip', () => {
    render(<QuickSwitcher />);

    const close = screen.getByRole('button', { name: 'Close search' });
    expect(close).toHaveClass('close-button');
    expect(close).toHaveAttribute('title', 'Close (Esc)');
    expect(close.parentElement).toBe(screen.getByRole('combobox').parentElement);
    const legend = document.querySelector('.quick-switcher-footer');
    expect(legend).toHaveTextContent('navigate');
    expect(legend).toHaveTextContent('open');
    expect(legend).not.toHaveTextContent(/esc|close/i);

    fireEvent.click(close);
    expect(useQuickSwitcherStore.getState().isOpen).toBe(false);
  });

  it('shows a close button beside the input on a phone that closes the search', () => {
    vi.mocked(isMobilePlatform).mockReturnValue(true);
    render(<QuickSwitcher />);

    const close = screen.getByRole('button', { name: 'Close search' });
    expect(close.parentElement).toBe(screen.getByRole('combobox').parentElement);
    // The shared ×; mobile.css makes every one a 44pt target.
    expect(close).toHaveClass('close-button');

    fireEvent.click(close);
    expect(useQuickSwitcherStore.getState().isOpen).toBe(false);
  });
});

describe('QuickSwitcher text search', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    notesHarness.loadNote.mockClear();
    search.invoke.mockReset();
    search.invoke.mockResolvedValue([
      {
        filename: 'Groceries.md',
        path: 'notes/Groceries.md',
        snippet: 'milk and eggs',
        lineNumber: 1,
        matchCount: 1,
        isDaily: false,
        isWeekly: false,
        folderPath: null,
      },
    ]);
    useQuickSwitcherStore.setState({ recentSearches: [], pinnedNoteIds: [] });
    useQuickSwitcherStore.getState().open();
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.mocked(isMobilePlatform).mockReturnValue(false);
  });

  async function typeQuery(query: string) {
    fireEvent.change(screen.getByRole('combobox'), { target: { value: query } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });
  }

  it('finds notes by the words in them, below the title matches', async () => {
    render(<QuickSwitcher />);
    await typeQuery('eggs');

    expect(search.invoke).toHaveBeenCalledWith('search_notes_content', {
      query: 'eggs',
      maxResults: 30,
    });
    expect(screen.getByText('In note text')).toBeInTheDocument();
    const mark = screen.getByText('eggs', { selector: 'mark' });
    expect(mark.closest('.search-preview')).not.toBeNull();

    const row = Array.from(document.querySelectorAll('.quick-switcher-item-title')).find(
      (title) => title.textContent === 'Groceries'
    );
    fireEvent.click(row?.closest('button') as HTMLButtonElement);
    expect(notesHarness.loadNote).toHaveBeenCalledWith(notesHarness.groceries);
  });

  it('keeps a title match first and does not list it twice', async () => {
    search.invoke.mockResolvedValue([
      {
        filename: 'Keyboard.md',
        path: 'notes/Keyboard.md',
        snippet: 'keyboard shortcuts',
        lineNumber: 1,
        matchCount: 1,
        isDaily: false,
        isWeekly: false,
        folderPath: null,
      },
    ]);
    render(<QuickSwitcher />);
    await typeQuery('keyb');

    expect(screen.queryByText('In note text')).not.toBeInTheDocument();
    expect(screen.getAllByRole('button', { name: 'Pin note' })).toHaveLength(1);
  });

  function selectedTitle() {
    return document.querySelector('.quick-switcher-item-selected .quick-switcher-item-title')
      ?.textContent;
  }

  it('keeps the highlighted action highlighted when text hits arrive above it', async () => {
    useSettingsStore.setState({ isSettingsOpen: false });
    render(<QuickSwitcher />);
    fireEvent.change(screen.getByRole('combobox'), { target: { value: 'settings' } });
    expect(selectedTitle()).toBe('Open Settings');

    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });
    expect(screen.getByText('In note text')).toBeInTheDocument();
    expect(selectedTitle()).toBe('Open Settings');

    fireEvent.keyDown(screen.getByRole('combobox'), { key: 'Enter' });
    expect(notesHarness.loadNote).not.toHaveBeenCalled();
    expect(useSettingsStore.getState().isSettingsOpen).toBe(true);
  });

  it('keeps an action the user arrowed onto when text hits arrive', async () => {
    render(<QuickSwitcher />);
    fireEvent.change(screen.getByRole('combobox'), { target: { value: 'note' } });
    fireEvent.keyDown(screen.getByRole('combobox'), { key: 'ArrowDown' });
    const arrowedTo = selectedTitle();
    expect(arrowedTo).toBe('New Note');

    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });
    expect(screen.getByText('In note text')).toBeInTheDocument();
    expect(selectedTitle()).toBe(arrowedTo);
  });

  it('on a phone, offers only what works there, without shortcut glyphs', () => {
    vi.mocked(isMobilePlatform).mockReturnValue(true);
    const { container } = render(<QuickSwitcher />);

    expect(screen.getByRole('combobox')).toHaveAttribute('placeholder', 'Search notes');
    const titles = Array.from(container.querySelectorAll('.quick-switcher-item-title')).map(
      (title) => title.textContent
    );
    expect(titles).toContain("Open Today's Note");
    for (const title of [
      'Toggle Timeline',
      'Toggle Theme',
      'Show Keyboard Shortcuts',
      'Switch Forge…',
      'New Note from Template…',
      // Its file dialog command is only registered on desktop.
      'Open File…',
    ]) {
      expect(titles).not.toContain(title);
    }
    expect(container.querySelector('.quick-switcher-section-header svg')).toBeNull();
  });
});

describe('QuickSwitcher Enter', () => {
  beforeEach(() => {
    notesHarness.loadNote.mockClear();
    search.invoke.mockReset();
    search.invoke.mockResolvedValue([]);
    useQuickSwitcherStore.setState({ recentSearches: [], pinnedNoteIds: [] });
    useQuickSwitcherStore.getState().open();
  });

  it.each([
    ['isComposing', { isComposing: true }],
    ['keyCode 229', { keyCode: 229 }],
  ])('does not open the highlighted row while composing (%s)', (_name, init) => {
    render(<QuickSwitcher />);
    const input = screen.getByRole('combobox');
    fireEvent.change(input, { target: { value: 'Keyb' } });

    fireEvent.keyDown(input, { key: 'Enter', ...init });
    expect(notesHarness.loadNote).not.toHaveBeenCalled();

    fireEvent.keyDown(input, { key: 'Enter' });
    expect(notesHarness.loadNote).toHaveBeenCalledWith(notesHarness.note);
  });
});

describe('QuickSwitcher New Note from Template', () => {
  beforeEach(() => {
    notesHarness.createFromTemplate.mockClear();
    search.invoke.mockReset();
    search.invoke.mockImplementation(async (command: string) =>
      command === 'list_templates'
        ? [
            {
              id: 'meeting',
              name: 'Meeting',
              description: 'Agenda and actions',
              icon: 'users',
              isDefault: false,
              content: '',
            },
          ]
        : []
    );
    useQuickSwitcherStore.setState({ recentSearches: [], pinnedNoteIds: [] });
    useQuickSwitcherStore.getState().open();
  });

  it('creates a new note from the chosen template instead of pressing ⌘T', async () => {
    const keys: string[] = [];
    const recordKey = (event: KeyboardEvent) => keys.push(event.key);
    window.addEventListener('keydown', recordKey);
    render(<QuickSwitcher />);

    fireEvent.change(screen.getByRole('combobox'), { target: { value: 'from template' } });
    const command = [...document.querySelectorAll('.quick-switcher-item-title')].find(
      (title) => title.textContent === 'New Note from Template…'
    );
    fireEvent.click(command as Element);
    window.removeEventListener('keydown', recordKey);

    expect(keys).not.toContain('t');
    expect(useQuickSwitcherStore.getState().isOpen).toBe(false);
    fireEvent.click(await screen.findByText('Meeting'));

    expect(notesHarness.createFromTemplate).toHaveBeenCalledTimes(1);
    expect(notesHarness.createFromTemplate).toHaveBeenCalledWith('Untitled', 'meeting');
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });
});

describe('QuickSwitcher search field focus', () => {
  beforeEach(() => {
    useQuickSwitcherStore.setState({ isOpen: false, recentSearches: [], pinnedNoteIds: [] });
  });

  afterEach(() => {
    // Blurring the stand-in is what removes it.
    (document.activeElement as HTMLElement | null)?.blur();
    vi.mocked(isMobilePlatform).mockReturnValue(false);
  });

  it('takes focus from the keyboard stand-in as it opens on a phone', () => {
    vi.mocked(isMobilePlatform).mockReturnValue(true);
    render(<QuickSwitcher />);

    holdKeyboard();
    act(() => useQuickSwitcherStore.getState().open());

    expect(document.activeElement).toBe(screen.getByRole('combobox'));
  });
});

describe('Switch Forge command', () => {
  it.each(['overlay', 'pinned'] as const)(
    'opens the %s Index before showing the Forge picker',
    async (indexMode) => {
      useSettingsStore.setState({ indexMode });
      useOverlayStore.setState({ activeOverlay: null, isSidebarHidden: true });
      useForgeStore.setState({ loadForges: vi.fn().mockResolvedValue(undefined) });
      function IndexHarness() {
        const activeOverlay = useOverlayStore((s) => s.activeOverlay);
        const hidden = useOverlayStore((s) => s.isSidebarHidden);
        const visible = indexMode === 'pinned' ? !hidden : activeOverlay === 'index';
        return (
          <>
            {visible && <ForgeSwitcher onManage={() => {}} />}
            <QuickSwitcher />
          </>
        );
      }
      useQuickSwitcherStore.getState().open();
      render(<IndexHarness />);
      expect(screen.queryByRole('option', { name: /Switch Forge$/ })).not.toBeInTheDocument();
      fireEvent.change(screen.getByRole('combobox'), { target: { value: 'Switch Forge' } });
      fireEvent.click(screen.getByRole('option', { name: /Switch\s*Forge/ }));
      expect(await screen.findByRole('listbox', { name: 'Forges' })).toBeInTheDocument();
      expect(useQuickSwitcherStore.getState().isOpen).toBe(false);
    }
  );
});

describe('Switch Forge command without an Index', () => {
  it('leaves no request behind when the Index is switched off', () => {
    useSettingsStore.setState({ indexMode: 'off' });
    useOverlayStore.setState({ activeOverlay: null });
    useQuickSwitcherStore.getState().open();
    const { unmount } = render(<QuickSwitcher />);
    try {
      fireEvent.change(screen.getByRole('combobox'), { target: { value: 'Switch Forge' } });
      fireEvent.click(screen.getByRole('option', { name: /Switch\s*Forge/ }));
      expect(useForgeStore.getState().switcherRequested).toBe(false);
      expect(useOverlayStore.getState().activeOverlay).toBeNull();
    } finally {
      unmount();
      useSettingsStore.setState({ indexMode: 'overlay' });
    }
  });
});

describe('closed QuickSwitcher search work', () => {
  it('does not read note titles again on a save after closing a populated search', () => {
    const titleRead = vi.fn(() => 'Keyboard.md');
    const trackedNote = {
      ...notesHarness.note,
      get name() {
        return titleRead();
      },
    };
    notesHarness.notes = [trackedNote];
    useQuickSwitcherStore.getState().open();
    const { rerender, unmount } = render(<QuickSwitcher />);
    try {
      fireEvent.change(screen.getByRole('combobox'), { target: { value: 'key' } });
      expect(titleRead).toHaveBeenCalled();
      fireEvent.click(screen.getByRole('button', { name: 'Close search' }));
      titleRead.mockClear();
      notesHarness.notes = [trackedNote];
      rerender(<QuickSwitcher />);
      expect(titleRead).not.toHaveBeenCalled();
    } finally {
      unmount();
      notesHarness.notes = null;
    }
  });
});

describe('QuickSwitcher keyboard selection', () => {
  const scrollIntoView = vi.fn();
  const original = Element.prototype.scrollIntoView;

  beforeEach(() => {
    vi.mocked(isMobilePlatform).mockReturnValue(false);
    scrollIntoView.mockClear();
    Element.prototype.scrollIntoView = scrollIntoView;
    useNoteStore.setState({ recentNoteIds: [notesHarness.note.path] });
    useQuickSwitcherStore.setState({ isOpen: true, recentSearches: [], pinnedNoteIds: [] });
  });

  afterEach(() => {
    Element.prototype.scrollIntoView = original;
  });

  it('scrolls the highlighted row into view as the arrows move it', () => {
    render(<QuickSwitcher />);
    const input = screen.getByRole('combobox');
    scrollIntoView.mockClear();

    fireEvent.keyDown(input, { key: 'ArrowDown' });
    fireEvent.keyDown(input, { key: 'ArrowDown' });

    expect(scrollIntoView).toHaveBeenCalledTimes(2);
    expect(scrollIntoView).toHaveBeenLastCalledWith({ block: 'nearest' });
    expect(scrollIntoView.mock.contexts[1]).toBe(screen.getByRole('option', { selected: true }));
  });

  it('does not scroll the list when the pointer moves the highlight', () => {
    render(<QuickSwitcher />);
    scrollIntoView.mockClear();

    fireEvent.mouseEnter(screen.getAllByRole('option')[2]);

    expect(screen.getAllByRole('option')[2]).toHaveAttribute('aria-selected', 'true');
    expect(scrollIntoView).not.toHaveBeenCalled();
  });

  it('tells a screen reader which result is highlighted', () => {
    render(<QuickSwitcher />);
    const input = screen.getByRole('combobox', { name: 'Search notes and commands' });
    const list = screen.getByRole('listbox');
    expect(input).toHaveAttribute('aria-controls', list.id);

    const options = screen.getAllByRole('option');
    expect(input).toHaveAttribute('aria-activedescendant', options[0].id);
    expect(options[0]).toHaveAttribute('aria-selected', 'true');

    fireEvent.keyDown(input, { key: 'ArrowDown' });

    expect(input).toHaveAttribute('aria-activedescendant', options[1].id);
    expect(screen.getAllByRole('option', { selected: true })).toEqual([options[1]]);
  });
});

describe('QuickSwitcher outside press', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    useQuickSwitcherStore.setState({ recentSearches: [], pinnedNoteIds: [] });
    useOverlayStore.getState().openSurface('search');
  });

  afterEach(() => {
    vi.useRealTimers();
    useOverlayStore.getState().closeOverlay();
    document.body.replaceChildren();
  });

  it("stays open when the phone keyboard's Done row is pressed", () => {
    const bar = document.createElement('div');
    bar.className = 'mobile-field-keyboard-bar';
    const done = bar.appendChild(document.createElement('button'));
    document.body.appendChild(bar);
    render(<QuickSwitcher />);
    act(() => vi.runOnlyPendingTimers());

    fireEvent.mouseDown(done);
    expect(useQuickSwitcherStore.getState().isOpen).toBe(true);

    fireEvent.mouseDown(document.body);
    expect(useQuickSwitcherStore.getState().isOpen).toBe(false);
  });
});
