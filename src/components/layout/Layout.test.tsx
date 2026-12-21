import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { format } from 'date-fns';
import {
  useNoteStore,
  useOverlayStore,
  useQuickSwitcherStore,
  useSettingsStore,
  useTimelineStore,
} from '@/stores';
import { isMobilePlatform, isTabletPlatform } from '@/lib/platform';
import { useElementWidth } from '@/hooks/useElementWidth';
import type { Note } from '@/types';
import { Layout } from './Layout';

vi.mock('@/lib/platform', () => ({
  isMobilePlatform: vi.fn(() => false),
  isTabletPlatform: vi.fn(() => false),
}));
vi.mock('@/hooks/useElementWidth', () => ({ useElementWidth: vi.fn(() => null) }));

const notes = vi.hoisted(() => ({
  loadDailyNote: vi.fn(async (_date: Date) => undefined),
}));

vi.mock('@/hooks/useNotes', () => ({
  useNotes: () => ({ loadDailyNote: notes.loadDailyNote }),
}));

vi.mock('../editor/Editor', () => ({
  Editor: () => <main data-testid="editor">Editor</main>,
}));

vi.mock('../sidebar/Sidebar', () => ({
  Sidebar: () => <aside data-testid="sidebar">Sidebar</aside>,
}));

vi.mock('./RightPanel', () => ({
  RightPanel: () => <aside data-testid="right-panel">Right panel</aside>,
}));

vi.mock('./IconRail', () => ({
  IconRail: ({ side }: { side?: string }) => (
    <aside data-testid="icon-rail" data-side={side}>
      Rail
    </aside>
  ),
}));

vi.mock('@/components/index-overlay/IndexOverlay', () => ({
  IndexOverlay: ({ isOpen }: { isOpen: boolean }) =>
    isOpen ? <section data-testid="index-overlay">Index</section> : null,
}));

vi.mock('@/components/agenda-overlay/AgendaOverlay', () => ({
  AgendaOverlay: ({ isOpen }: { isOpen: boolean }) =>
    isOpen ? <section data-testid="agenda-overlay">Agenda</section> : null,
}));

describe('Layout navigation surfaces', () => {
  beforeEach(() => {
    localStorage.clear();
    useSettingsStore.getState().resetToDefaults();
    useOverlayStore.setState({
      activeOverlay: null,
      isSidebarHidden: false,
      isRightPanelHidden: false,
    });
    useTimelineStore.getState().close();
  });

  it('renders the default rail and editor with both surfaces in overlay mode', () => {
    render(<Layout />);

    expect(screen.getByTestId('icon-rail')).toBeInTheDocument();
    expect(screen.getByTestId('editor')).toBeInTheDocument();
    expect(screen.queryByTestId('sidebar')).not.toBeInTheDocument();
    expect(screen.queryByTestId('right-panel')).not.toBeInTheDocument();
    expect(screen.queryByTestId('index-overlay')).not.toBeInTheDocument();
    expect(screen.queryByTestId('agenda-overlay')).not.toBeInTheDocument();
    expect(screen.getByRole('navigation', { name: 'App navigation' })).toBeInTheDocument();
  });

  it('uses the same transient toggle to hide a pinned sidebar', () => {
    useSettingsStore.getState().setIndexMode('pinned');
    render(<Layout />);
    expect(screen.getByTestId('sidebar')).toBeInTheDocument();

    act(() => useOverlayStore.getState().toggleIndex(true));

    expect(screen.queryByTestId('sidebar')).not.toBeInTheDocument();
    expect(useSettingsStore.getState().indexMode).toBe('pinned');
    expect(screen.queryByTestId('index-overlay')).not.toBeInTheDocument();
  });

  it('keeps both pinned columns inside the content sibling beside the rail', () => {
    useSettingsStore.getState().setIndexMode('pinned');
    useSettingsStore.getState().setAgendaMode('pinned');
    render(<Layout />);

    const contentArea = screen.getByTestId('app-content-area');
    expect(screen.getByTestId('sidebar').parentElement?.parentElement).toBe(contentArea);
    expect(screen.getByTestId('right-panel').parentElement?.parentElement).toBe(contentArea);
    expect(screen.getByTestId('right-panel').parentElement).toHaveClass('min-h-0');
  });

  it('removes the rail when its layout setting is off', () => {
    useSettingsStore.setState({ showIconRail: false });
    render(<Layout />);

    expect(screen.queryByTestId('icon-rail')).not.toBeInTheDocument();
  });

  it('insets overlays through the rail content sibling only while the rail is shown', () => {
    render(<Layout />);

    act(() => useOverlayStore.getState().openIndex(false));

    const rail = screen.getByTestId('icon-rail');
    const contentArea = screen.getByTestId('app-content-area');
    expect(screen.getByTestId('index-overlay').parentElement).toBe(contentArea);

    act(() => useOverlayStore.getState().openAgenda(false));

    expect(rail.parentElement).toBe(contentArea.parentElement);
    expect(screen.getByTestId('agenda-overlay').parentElement).toBe(contentArea);
    expect(contentArea).toHaveClass('flex-1', 'min-w-0');
    expect(contentArea.parentElement?.firstElementChild).toBe(rail);

    act(() => useSettingsStore.setState({ showIconRail: false }));

    expect(screen.queryByTestId('icon-rail')).not.toBeInTheDocument();
    expect(screen.getByTestId('agenda-overlay').parentElement).toBe(contentArea);
    expect(contentArea.parentElement?.firstElementChild).toBe(contentArea);
  });

  it('replaces one unpinned overlay with the other', () => {
    render(<Layout />);

    act(() => useOverlayStore.getState().openIndex(false));
    expect(screen.getByTestId('index-overlay')).toBeInTheDocument();

    act(() => useOverlayStore.getState().openAgenda(false));
    expect(screen.queryByTestId('index-overlay')).not.toBeInTheDocument();
    expect(screen.getByTestId('agenda-overlay')).toBeInTheDocument();
  });

  describe('with the rail on the right', () => {
    beforeEach(() => {
      useSettingsStore.setState({
        iconRailSide: 'right',
        indexMode: 'pinned',
        agendaMode: 'pinned',
      });
    });

    it('puts the rail on the right edge with the Index beside it and the Agenda opposite', () => {
      render(<Layout />);

      const rail = screen.getByTestId('icon-rail');
      const content = screen.getByTestId('app-content-area');
      expect(rail).toHaveAttribute('data-side', 'right');
      expect(content.parentElement?.firstElementChild).toBe(content);
      expect(content.parentElement?.lastElementChild).toBe(rail);
      expect(document.documentElement).toHaveClass('icon-rail-right');

      const columns = Array.from(content.children);
      const indexColumn = screen.getByTestId('sidebar').parentElement as HTMLElement;
      const agendaColumn = screen.getByTestId('right-panel').parentElement as HTMLElement;
      const editorColumn = screen.getByTestId('editor').parentElement as HTMLElement;
      expect(columns.indexOf(agendaColumn)).toBeLessThan(columns.indexOf(editorColumn));
      expect(columns.indexOf(editorColumn)).toBeLessThan(columns.indexOf(indexColumn));

      // Hairlines stay on each column's edge facing the note.
      expect(indexColumn.style.borderLeft).toContain('var(--border-default)');
      expect(indexColumn.style.borderRight).toBe('');
      expect(agendaColumn.style.borderRight).toContain('var(--border-default)');
      expect(agendaColumn.style.borderLeft).toBe('');
      expect(indexColumn.querySelector('.cursor-col-resize')).toHaveClass('left-0');
      expect(agendaColumn.querySelector('.cursor-col-resize')).toHaveClass('right-0');
    });

    it('widens each column when its handle is dragged towards the note', () => {
      useSettingsStore.setState({ sidebarWidth: 280, rightPanelWidth: 288 });
      render(<Layout />);

      const indexHandle = screen
        .getByTestId('sidebar')
        .parentElement?.querySelector('.cursor-col-resize') as HTMLElement;
      fireEvent.mouseDown(indexHandle, { clientX: 900 });
      fireEvent.mouseMove(document, { clientX: 860 });
      fireEvent.mouseUp(document);
      expect(useSettingsStore.getState().sidebarWidth).toBe(320);

      const agendaHandle = screen
        .getByTestId('right-panel')
        .parentElement?.querySelector('.cursor-col-resize') as HTMLElement;
      fireEvent.mouseDown(agendaHandle, { clientX: 300 });
      fireEvent.mouseMove(document, { clientX: 340 });
      fireEvent.mouseUp(document);
      expect(useSettingsStore.getState().rightPanelWidth).toBe(328);
    });

    it('drops the right-edge class when the rail goes back to the left', () => {
      render(<Layout />);
      act(() => useSettingsStore.getState().setIconRailSide('left'));

      const content = screen.getByTestId('app-content-area');
      expect(content.parentElement?.firstElementChild).toBe(screen.getByTestId('icon-rail'));
      expect(document.documentElement).not.toHaveClass('icon-rail-right');
    });
  });

  it('renders the resize handles beside pinned columns on desktop', () => {
    useSettingsStore.setState({ indexMode: 'pinned', agendaMode: 'pinned' });
    const { container } = render(<Layout />);

    expect(container.querySelectorAll('.cursor-col-resize').length).toBeGreaterThan(0);
    expect(container.firstElementChild).toHaveClass('h-screen');
    expect(screen.queryByRole('banner')).not.toBeInTheDocument();
  });
});

describe('Layout on a phone', () => {
  const todayStr = format(new Date(), 'yyyy-MM-dd');
  const todayNote: Note = {
    id: `daily/${todayStr}.md`,
    title: 'Today',
    content: '<p>Hi</p>',
    createdAt: new Date(),
    updatedAt: new Date(),
    isDaily: true,
    isWeekly: false,
    date: todayStr,
  };

  beforeEach(() => {
    vi.mocked(isMobilePlatform).mockReturnValue(true);
    vi.mocked(isTabletPlatform).mockReturnValue(false);
    vi.mocked(useElementWidth).mockReturnValue(390);
    notes.loadDailyNote.mockClear();
    localStorage.clear();
    useSettingsStore.getState().resetToDefaults();
    useOverlayStore.setState({
      activeOverlay: null,
      isSidebarHidden: false,
      isRightPanelHidden: false,
    });
    useTimelineStore.getState().close();
    useNoteStore.setState({
      notes: [],
      openTabs: [],
      activeTabId: null,
      currentNote: null,
      isLoading: false,
    });
  });

  afterEach(() => {
    vi.mocked(isMobilePlatform).mockReturnValue(false);
    vi.mocked(isTabletPlatform).mockReturnValue(false);
    vi.mocked(useElementWidth).mockReturnValue(null);
    document.documentElement.style.removeProperty('--app-height');
  });

  describe('with the sidebar hidden for a full-screen note', () => {
    const rail = () => screen.queryByTestId('icon-rail');
    beforeEach(() => {
      useSettingsStore.setState({ noteFullScreen: true });
      useNoteStore.setState({
        openTabs: [todayNote],
        activeTabId: todayNote.id,
        currentNote: todayNote,
      });
    });

    it('takes the rail away while a note is on screen', () => {
      render(<Layout />);
      expect(rail()).toBeNull();
      expect(document.documentElement).not.toHaveClass('has-icon-rail');
    });

    it('takes a pinned Index away with it on an iPad', () => {
      vi.mocked(isTabletPlatform).mockReturnValue(true);
      vi.mocked(useElementWidth).mockReturnValue(1024);
      useSettingsStore.setState({ indexMode: 'pinned' });
      render(<Layout />);
      expect(screen.queryByTestId('sidebar')).toBeNull();
      act(() => useSettingsStore.setState({ noteFullScreen: false }));
      expect(screen.getByTestId('sidebar')).toBeInTheDocument();
      expect(rail()).toBeInTheDocument();
    });

    it('keeps the rail on Home, on a page, in Search and in Settings, which leave by it', () => {
      render(<Layout />);
      act(() => useOverlayStore.setState({ activeOverlay: 'index' }));
      expect(rail()).toBeInTheDocument();
      act(() => useOverlayStore.setState({ activeOverlay: null }));
      expect(rail()).toBeNull();
      act(() => useSettingsStore.setState({ isSettingsOpen: true }));
      expect(rail()).toBeInTheDocument();
      act(() => useSettingsStore.setState({ isSettingsOpen: false }));
      act(() => useQuickSwitcherStore.setState({ isOpen: true }));
      expect(rail()).toBeInTheDocument();
      act(() => useQuickSwitcherStore.setState({ isOpen: false }));
      act(() => useNoteStore.setState({ openTabs: [], activeTabId: null, currentNote: null }));
      expect(rail()).toBeInTheDocument();
    });

    it('never hides the rail on the desktop', () => {
      vi.mocked(isMobilePlatform).mockReturnValue(false);
      render(<Layout />);
      expect(rail()).toBeInTheDocument();
    });
  });

  it('keeps saved pinned desktop columns out of the phone layout', () => {
    useSettingsStore.setState({ indexMode: 'pinned', agendaMode: 'pinned' });
    useNoteStore.setState({
      openTabs: [todayNote],
      activeTabId: todayNote.id,
      currentNote: todayNote,
    });
    const { container } = render(<Layout />);

    expect(screen.queryByTestId('sidebar')).not.toBeInTheDocument();
    expect(screen.queryByTestId('right-panel')).not.toBeInTheDocument();
    expect(container.querySelectorAll('.cursor-col-resize')).toHaveLength(0);
  });

  // The footer's Index · Agenda · Settings menu repeated the rail beside it.
  it('leaves Index, Agenda and Settings to the rail', () => {
    render(<Layout />);

    expect(screen.getByTestId('icon-rail')).toBeInTheDocument();
    expect(screen.queryByRole('navigation', { name: 'App navigation' })).not.toBeInTheDocument();
  });

  it('keeps an iPhone in page navigation when rotated', () => {
    vi.mocked(useElementWidth).mockReturnValue(852);
    render(<Layout />);
    expect(useSettingsStore.getState().indexMode).toBe('overlay');
    expect(screen.queryByTestId('sidebar')).not.toBeInTheDocument();
  });

  it('keeps the iPad editor and note intact while its window changes width', () => {
    vi.mocked(isTabletPlatform).mockReturnValue(true);
    vi.mocked(useElementWidth).mockReturnValue(744);
    useNoteStore.setState({
      openTabs: [todayNote],
      activeTabId: todayNote.id,
      currentNote: todayNote,
    });
    const { rerender, container } = render(<Layout />);
    expect(screen.getByTestId('sidebar')).toBeInTheDocument();
    expect(screen.getByTestId('editor')).toBeInTheDocument();
    expect(screen.getByTestId('sidebar').parentElement).toHaveStyle({ width: '280px' });
    expect(screen.queryByTestId('right-panel')).not.toBeInTheDocument();
    expect(container.querySelectorAll('.cursor-col-resize')).toHaveLength(0);

    vi.mocked(useElementWidth).mockReturnValue(500);
    rerender(<Layout />);
    expect(screen.queryByTestId('sidebar')).not.toBeInTheDocument();
    expect(useSettingsStore.getState().indexMode).toBe('overlay');
    expect(useNoteStore.getState().currentNote).toEqual(todayNote);

    vi.mocked(useElementWidth).mockReturnValue(1000);
    rerender(<Layout />);
    expect(screen.getByTestId('sidebar')).toBeInTheDocument();
    expect(useNoteStore.getState().activeTabId).toBe(todayNote.id);
  });

  it('sizes the shell from the visual viewport instead of the screen', () => {
    useNoteStore.setState({
      openTabs: [todayNote],
      activeTabId: todayNote.id,
      currentNote: todayNote,
    });
    const { container } = render(<Layout />);

    const shell = container.firstElementChild as HTMLElement;
    expect(shell).not.toHaveClass('h-screen');
    expect(shell.style.height).toBe('var(--app-height)');
    expect(document.documentElement.style.getPropertyValue('--app-height')).toBe(
      `${window.innerHeight}px`
    );
  });
});

describe('Layout in a window too narrow for its pinned columns', () => {
  beforeEach(() => {
    localStorage.clear();
    vi.mocked(isMobilePlatform).mockReturnValue(false);
    useSettingsStore.getState().resetToDefaults();
    useSettingsStore.setState({
      indexMode: 'pinned',
      agendaMode: 'pinned',
      sidebarWidth: 400,
      rightPanelWidth: 500,
    });
    useOverlayStore.setState({
      activeOverlay: null,
      isSidebarHidden: false,
      isRightPanelHidden: false,
      foldedByWidth: null,
    });
    vi.mocked(useElementWidth).mockReturnValue(900);
  });

  afterEach(() => {
    vi.mocked(useElementWidth).mockReturnValue(null);
    useOverlayStore.setState({ foldedByWidth: null, activeOverlay: null });
  });

  it('summons a folded Index and Agenda over the note instead of squeezing the editor out', () => {
    render(<Layout />);
    expect(screen.queryByTestId('sidebar')).not.toBeInTheDocument();
    expect(screen.queryByTestId('right-panel')).not.toBeInTheDocument();

    act(() => useOverlayStore.getState().toggleIndex(true));
    expect(screen.getByTestId('index-overlay')).toBeInTheDocument();
    expect(screen.queryByTestId('sidebar')).not.toBeInTheDocument();

    act(() => useOverlayStore.getState().toggleAgenda(true));
    expect(screen.getByTestId('agenda-overlay')).toBeInTheDocument();
    expect(screen.queryByTestId('index-overlay')).not.toBeInTheDocument();
    expect(screen.queryByTestId('sidebar')).not.toBeInTheDocument();
    expect(screen.queryByTestId('right-panel')).not.toBeInTheDocument();
    expect(screen.getByTestId('editor')).toBeInTheDocument();
    expect(useSettingsStore.getState().indexMode).toBe('pinned');
    expect(useSettingsStore.getState().agendaMode).toBe('pinned');
  });

  it('puts the pinned columns back, and the summoned copy away, once the window widens', () => {
    const { rerender } = render(<Layout />);
    act(() => useOverlayStore.getState().toggleIndex(true));
    expect(screen.getByTestId('index-overlay')).toBeInTheDocument();

    vi.mocked(useElementWidth).mockReturnValue(2560);
    rerender(<Layout />);

    expect(screen.getByTestId('sidebar')).toBeInTheDocument();
    expect(screen.getByTestId('right-panel')).toBeInTheDocument();
    expect(screen.queryByTestId('index-overlay')).not.toBeInTheDocument();
    expect(useOverlayStore.getState().activeOverlay).toBeNull();
  });
});

describe('Layout column resize handles', () => {
  beforeEach(() => {
    localStorage.clear();
    vi.mocked(isMobilePlatform).mockReturnValue(false);
    useSettingsStore.getState().resetToDefaults();
    useSettingsStore.setState({ indexMode: 'pinned', agendaMode: 'pinned' });
    useOverlayStore.setState({
      activeOverlay: null,
      isSidebarHidden: false,
      isRightPanelHidden: false,
      foldedByWidth: null,
    });
  });

  it('are separators the keyboard can reach, announcing their width and limits', () => {
    render(<Layout />);
    const index = screen.getByRole('separator', { name: 'Resize Index' });

    expect(index).toHaveAttribute('tabindex', '0');
    expect(index).toHaveAttribute('aria-valuenow', '280');
    expect(index).toHaveAttribute('aria-valuemin', '200');
    expect(index).toHaveAttribute('aria-valuemax', '400');
    expect(screen.getByRole('separator', { name: 'Resize Agenda' })).toHaveAttribute(
      'aria-valuenow',
      '288'
    );
  });

  it('move with the arrow keys in the direction a drag would, and stop at the limits', () => {
    render(<Layout />);
    const index = screen.getByRole('separator', { name: 'Resize Index' });
    const agenda = screen.getByRole('separator', { name: 'Resize Agenda' });

    fireEvent.keyDown(index, { key: 'ArrowRight' });
    expect(useSettingsStore.getState().sidebarWidth).toBe(296);
    fireEvent.keyDown(index, { key: 'ArrowLeft' });
    fireEvent.keyDown(index, { key: 'ArrowLeft' });
    expect(useSettingsStore.getState().sidebarWidth).toBe(264);
    fireEvent.keyDown(index, { key: 'End' });
    expect(useSettingsStore.getState().sidebarWidth).toBe(400);
    fireEvent.keyDown(index, { key: 'ArrowRight' });
    expect(useSettingsStore.getState().sidebarWidth).toBe(400);

    fireEvent.keyDown(agenda, { key: 'ArrowLeft' });
    expect(useSettingsStore.getState().rightPanelWidth).toBe(304);
    fireEvent.keyDown(agenda, { key: 'Home' });
    expect(useSettingsStore.getState().rightPanelWidth).toBe(250);
  });

  it('mirror their directions when the rail sits on the right', () => {
    useSettingsStore.setState({ iconRailSide: 'right' });
    render(<Layout />);

    fireEvent.keyDown(screen.getByRole('separator', { name: 'Resize Index' }), {
      key: 'ArrowLeft',
    });
    expect(useSettingsStore.getState().sidebarWidth).toBe(296);
  });

  it('go back to the default width on a double-click', () => {
    useSettingsStore.setState({ sidebarWidth: 390 });
    render(<Layout />);

    fireEvent.doubleClick(screen.getByRole('separator', { name: 'Resize Index' }));

    expect(useSettingsStore.getState().sidebarWidth).toBe(280);
  });
});

describe('Layout column resizing in a window with little room to spare', () => {
  beforeEach(() => {
    localStorage.clear();
    vi.mocked(isMobilePlatform).mockReturnValue(false);
    useSettingsStore.getState().resetToDefaults();
    useSettingsStore.setState({ indexMode: 'pinned', agendaMode: 'pinned' });
    useOverlayStore.setState({
      activeOverlay: null,
      isSidebarHidden: false,
      isRightPanelHidden: false,
      foldedByWidth: null,
    });
    vi.mocked(useElementWidth).mockReturnValue(1100);
  });

  afterEach(() => {
    vi.mocked(useElementWidth).mockReturnValue(null);
    useOverlayStore.setState({ foldedByWidth: null, activeOverlay: null });
  });

  const expectColumnsShowing = () => {
    expect(useOverlayStore.getState().foldedByWidth).toBeNull();
    expect(screen.getByTestId('sidebar')).toBeInTheDocument();
    expect(screen.getByTestId('right-panel')).toBeInTheDocument();
    expect(screen.getByRole('separator', { name: 'Resize Index' })).toBeInTheDocument();
  };

  it('stops a keyboard resize where the editor would get too narrow, so the columns never fold', () => {
    render(<Layout />);

    fireEvent.keyDown(screen.getByRole('separator', { name: 'Resize Index' }), { key: 'End' });

    expect(useSettingsStore.getState().sidebarWidth).toBe(344);
    expectColumnsShowing();

    fireEvent.keyDown(screen.getByRole('separator', { name: 'Resize Agenda' }), { key: 'End' });
    expect(useSettingsStore.getState().rightPanelWidth).toBe(288);
    expectColumnsShowing();

    fireEvent.keyDown(screen.getByRole('separator', { name: 'Resize Index' }), { key: 'Home' });
    expect(useSettingsStore.getState().sidebarWidth).toBe(200);
  });

  it('announces the widest each column can go in this window', () => {
    render(<Layout />);

    expect(screen.getByRole('separator', { name: 'Resize Index' })).toHaveAttribute(
      'aria-valuemax',
      '344'
    );
    expect(screen.getByRole('separator', { name: 'Resize Agenda' })).toHaveAttribute(
      'aria-valuemax',
      '352'
    );
  });

  it('stops a drag at the same point', () => {
    render(<Layout />);
    const grip = screen.getByRole('separator', { name: 'Resize Index' })
      .nextElementSibling as HTMLElement;

    fireEvent.mouseDown(grip, { clientX: 328 });
    fireEvent.mouseMove(document, { clientX: 900 });
    fireEvent.mouseUp(document);

    expect(useSettingsStore.getState().sidebarWidth).toBe(344);
    expectColumnsShowing();
  });

  it('resets to the default width only as far as the window allows', () => {
    useSettingsStore.setState({ sidebarWidth: 220, rightPanelWidth: 400 });
    render(<Layout />);

    fireEvent.doubleClick(screen.getByRole('separator', { name: 'Resize Index' }));

    expect(useSettingsStore.getState().sidebarWidth).toBe(232);
    expectColumnsShowing();
  });
});
