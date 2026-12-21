import React, { Suspense, lazy, useState, useCallback, useEffect, useRef } from 'react';
import { Sidebar } from '../sidebar/Sidebar';
import { Editor } from '../editor/Editor';
import { RightPanel } from './RightPanel';
import { IndexOverlay } from '@/components/index-overlay/IndexOverlay';
import { AgendaOverlay } from '@/components/agenda-overlay/AgendaOverlay';
import { EditorNavigation } from './EditorNavigation';
import { IconRail } from './IconRail';
import {
  useNoteStore,
  useOverlayStore,
  useQuickSwitcherStore,
  useSettingsStore,
  useTimelineStore,
} from '@/stores';
import { useElementWidth } from '@/hooks/useElementWidth';
import { useVisualViewportHeight } from '@/hooks/useVisualViewportHeight';
import { isMobilePlatform, isTabletPlatform } from '@/lib/platform';

// Kept out of the main bundle until the Timeline is first opened.
const TimelineView = lazy(() => import('../timeline').then((m) => ({ default: m.TimelineView })));
const TrashPage = lazy(() =>
  import('../sidebar/TrashPage').then((m) => ({ default: m.TrashPage }))
);

const LEFT_SIDEBAR_MIN = 200;
const LEFT_SIDEBAR_MAX = 400;
const RIGHT_PANEL_MIN = 250;
const RIGHT_PANEL_MAX = 500;
const LEFT_SIDEBAR_DEFAULT = 280;
const RIGHT_PANEL_DEFAULT = 288;
const RESIZE_KEY_STEP = 16;

/**
 * The narrowest the editor may become before the pinned columns fold away.
 * Below this a note is a few words per line and the window is unusable as a
 * writing surface, which is the one thing it cannot stop being.
 */
const EDITOR_MIN_WIDTH = 420;

/** `IconRail`'s own width — mirrors `--rail-width` in index.css. */
const RAIL_WIDTH = 48;

type ResizeTarget = 'left' | 'right' | null;

export function Layout() {
  const {
    sidebarWidth,
    rightPanelWidth,
    showIconRail,
    iconRailSide,
    indexMode,
    agendaMode,
    noteFullScreen,
    isSettingsOpen,
    setSidebarWidth,
    setRightPanelWidth,
  } = useSettingsStore();
  const isTimelineOpen = useTimelineStore((s) => s.isOpen);
  const { activeOverlay, isSidebarHidden, isRightPanelHidden, foldedByWidth, closeOverlay } =
    useOverlayStore();
  const isFolded = foldedByWidth !== null;
  const indexSummoned = indexMode === 'overlay' || (indexMode === 'pinned' && isFolded);
  const agendaSummoned = agendaMode === 'overlay' || (agendaMode === 'pinned' && isFolded);

  // On a phone the shell follows the visual viewport, so the software
  // keyboard shrinks it instead of covering the bottom of the editor; there
  // are no resizable columns either. See `useVisualViewportHeight`.
  const isMobile = isMobilePlatform();
  useVisualViewportHeight();

  const [shell, setShell] = useState<HTMLDivElement | null>(null);
  const windowWidth = useElementWidth(shell);

  // A column wider than this folds both columns away, and their resize handles
  // with them, leaving no way to narrow it again.
  const widestLeft =
    windowWidth === null
      ? LEFT_SIDEBAR_MAX
      : Math.max(
          LEFT_SIDEBAR_MIN,
          Math.min(
            LEFT_SIDEBAR_MAX,
            windowWidth -
              RAIL_WIDTH -
              EDITOR_MIN_WIDTH -
              (agendaMode === 'pinned' ? rightPanelWidth : 0)
          )
        );
  const widestRight =
    windowWidth === null
      ? RIGHT_PANEL_MAX
      : Math.max(
          RIGHT_PANEL_MIN,
          Math.min(
            RIGHT_PANEL_MAX,
            windowWidth -
              RAIL_WIDTH -
              EDITOR_MIN_WIDTH -
              (indexMode === 'pinned' ? sidebarWidth : 0)
          )
        );

  const [isResizing, setIsResizing] = useState<ResizeTarget>(null);
  const [isHovering, setIsHovering] = useState<ResizeTarget>(null);
  const startXRef = useRef(0);
  const startWidthRef = useRef(0);

  const handleMouseDown = useCallback(
    (target: ResizeTarget) => (e: React.MouseEvent) => {
      e.preventDefault();
      setIsResizing(target);
      startXRef.current = e.clientX;
      startWidthRef.current = target === 'left' ? sidebarWidth : rightPanelWidth;
    },
    [sidebarWidth, rightPanelWidth]
  );

  const railOnRight = iconRailSide === 'right';

  const handleMouseMove = useCallback(
    (e: MouseEvent) => {
      if (!isResizing) return;

      // Both columns swap sides with the rail, and so does the drag direction
      // that widens them.
      const delta = (e.clientX - startXRef.current) * (railOnRight ? -1 : 1);

      if (isResizing === 'left') {
        const newWidth = Math.min(
          widestLeft,
          Math.max(LEFT_SIDEBAR_MIN, startWidthRef.current + delta)
        );
        setSidebarWidth(newWidth);
      } else if (isResizing === 'right') {
        const newWidth = Math.min(
          widestRight,
          Math.max(RIGHT_PANEL_MIN, startWidthRef.current - delta)
        );
        setRightPanelWidth(newWidth);
      }
    },
    [isResizing, railOnRight, setSidebarWidth, setRightPanelWidth, widestLeft, widestRight]
  );

  const handleMouseUp = useCallback(() => {
    setIsResizing(null);
  }, []);

  useEffect(() => {
    if (isResizing) {
      document.addEventListener('mousemove', handleMouseMove);
      document.addEventListener('mouseup', handleMouseUp);
      document.body.style.userSelect = 'none';
      document.body.style.cursor = 'col-resize';
    }

    return () => {
      document.removeEventListener('mousemove', handleMouseMove);
      document.removeEventListener('mouseup', handleMouseUp);
      document.body.style.userSelect = '';
      document.body.style.cursor = '';
    };
  }, [isResizing, handleMouseMove, handleMouseUp]);

  useEffect(() => {
    if (
      (activeOverlay === 'index' && !indexSummoned) ||
      (activeOverlay === 'agenda' && !agendaSummoned)
    ) {
      closeOverlay();
    }
  }, [activeOverlay, agendaSummoned, closeOverlay, indexSummoned]);

  /**
   * Fold the pinned columns away once the window cannot hold them and a usable
   * editor at the same time, and unfold when it can again.
   *
   * Measured against the window, never against the editor: the editor's own
   * width is an *output* of this decision, so reading it back would let the
   * layout oscillate across the threshold. The settings are left alone — the
   * columns are still "pinned", just not showing — so the user's own choice
   * survives the resize, which is what `unfoldForWideWindow` restores.
   */
  const tabletSplit = isMobile && isTabletPlatform() && windowWidth !== null && windowWidth >= 700;
  const leftWidth = isMobile ? 280 : sidebarWidth;

  useEffect(() => {
    if (!isMobile || windowWidth === null) return;
    // Follow the iPad's actual window, including Split View. Phones always
    // keep page navigation, even when rotated to landscape.
    useSettingsStore.setState({
      indexMode: tabletSplit ? 'pinned' : 'overlay',
      agendaMode: 'overlay',
      showIconRail: true,
    });
  }, [isMobile, tabletSplit, windowWidth]);

  const pinnedColumnsWidth =
    (indexMode === 'pinned' ? leftWidth : 0) + (agendaMode === 'pinned' ? rightPanelWidth : 0);
  const isTooNarrow =
    windowWidth !== null &&
    windowWidth - RAIL_WIDTH - pinnedColumnsWidth < (isMobile ? 360 : EDITOR_MIN_WIDTH);

  useEffect(() => {
    const { foldForNarrowWindow, unfoldForWideWindow } = useOverlayStore.getState();
    if (isTooNarrow) foldForNarrowWindow();
    else unfoldForWideWindow();
  }, [isTooNarrow]);

  // The reader folded the chrome away. It only stays folded while a note is
  // what is on screen: Home, a page or Settings need the rail to leave by.
  const hasNote = useNoteStore((state) => state.currentNote !== null);
  const searchOpen = useQuickSwitcherStore((state) => state.isOpen);
  const noteFullScreenNow =
    isMobile &&
    noteFullScreen &&
    hasNote &&
    !isTimelineOpen &&
    activeOverlay === null &&
    !isSettingsOpen &&
    !searchOpen;

  const sidebarVisible =
    indexMode === 'pinned' &&
    !isSidebarHidden &&
    (!isMobile || (tabletSplit && !noteFullScreenNow));
  const rightPanelVisible = !isMobile && agendaMode === 'pinned' && !isRightPanelHidden;

  // While folded the rail is the only way back to the Index and the Agenda, so
  // it appears even for someone who has switched it off.
  const railVisible =
    (isMobile && !noteFullScreenNow) || (!isMobile && (showIconRail || isTooNarrow));

  // Publish the rail's presence so full-window surfaces outside this tree —
  // the graph is mounted at the App root, not inside the content area — can
  // start clear of it. See `--rail-width` in index.css.
  useEffect(() => {
    document.documentElement.classList.toggle('has-icon-rail', railVisible);
    return () => document.documentElement.classList.remove('has-icon-rail');
  }, [railVisible]);

  useEffect(() => {
    document.documentElement.classList.toggle('icon-rail-right', railOnRight);
    return () => document.documentElement.classList.remove('icon-rail-right');
  }, [railOnRight]);

  const resizeByKey = (target: Exclude<ResizeTarget, null>) => (e: React.KeyboardEvent) => {
    const [width, min, max, setWidth] =
      target === 'left'
        ? ([sidebarWidth, LEFT_SIDEBAR_MIN, widestLeft, setSidebarWidth] as const)
        : ([rightPanelWidth, RIGHT_PANEL_MIN, widestRight, setRightPanelWidth] as const);
    // The same directions as a drag: the handle moves with the arrow.
    const grows = (target === 'left') !== railOnRight ? 'ArrowRight' : 'ArrowLeft';
    let next: number;
    if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
      next = width + (e.key === grows ? RESIZE_KEY_STEP : -RESIZE_KEY_STEP);
    } else if (e.key === 'Home') {
      next = min;
    } else if (e.key === 'End') {
      next = max;
    } else {
      return;
    }
    e.preventDefault();
    setWidth(Math.min(max, Math.max(min, next)));
  };

  const resetWidth = (target: Exclude<ResizeTarget, null>) => () =>
    target === 'left'
      ? setSidebarWidth(Math.min(widestLeft, LEFT_SIDEBAR_DEFAULT))
      : setRightPanelWidth(Math.min(widestRight, RIGHT_PANEL_DEFAULT));

  const resizeHandles = (target: Exclude<ResizeTarget, null>, edge: 'left' | 'right') => (
    <>
      <div
        role="separator"
        aria-orientation="vertical"
        aria-label={target === 'left' ? 'Resize Index' : 'Resize Agenda'}
        aria-valuenow={target === 'left' ? sidebarWidth : rightPanelWidth}
        aria-valuemin={target === 'left' ? LEFT_SIDEBAR_MIN : RIGHT_PANEL_MIN}
        aria-valuemax={target === 'left' ? widestLeft : widestRight}
        tabIndex={0}
        onKeyDown={resizeByKey(target)}
        onDoubleClick={resetWidth(target)}
        className={`absolute top-0 ${edge === 'left' ? 'left-0' : 'right-0'} w-1 h-full cursor-col-resize z-10 transition-colors`}
        style={{
          transitionDuration: 'var(--duration-fast)',
          backgroundColor:
            isResizing === target
              ? 'var(--accent-primary)'
              : isHovering === target
                ? 'var(--border-strong)'
                : 'transparent',
        }}
        onMouseDown={handleMouseDown(target)}
        onMouseEnter={() => setIsHovering(target)}
        onMouseLeave={() => setIsHovering(null)}
      />

      {/* Extended hit area for easier grabbing */}
      <div
        className={`absolute top-0 ${edge === 'left' ? 'left-0' : 'right-0'} w-2 h-full cursor-col-resize z-10`}
        style={{ transform: `translateX(${edge === 'left' ? '-50%' : '50%'})` }}
        onMouseDown={handleMouseDown(target)}
        onDoubleClick={resetWidth(target)}
        onMouseEnter={() => setIsHovering(target)}
        onMouseLeave={() => setIsHovering(null)}
      />
    </>
  );

  const indexEdge = railOnRight ? 'left' : 'right';
  const agendaEdge = railOnRight ? 'right' : 'left';
  const sidebarColumn = sidebarVisible && (
    <div
      className="app-sidebar flex-shrink-0 relative"
      style={{
        width: `${leftWidth}px`,
        backgroundColor: 'var(--bg-sidebar)',
        borderLeft: railOnRight ? '1px solid var(--border-default)' : undefined,
        borderRight: railOnRight ? undefined : '1px solid var(--border-default)',
      }}
    >
      <Sidebar presentation={isMobile ? 'index' : 'panel'} autoFocusSearch={!isMobile} />

      {!isMobile && resizeHandles('left', indexEdge)}
    </div>
  );
  const rightPanelColumn = rightPanelVisible && (
    <div
      className="app-right-panel relative min-h-0 flex-shrink-0 overflow-hidden"
      style={{
        width: `${rightPanelWidth}px`,
        backgroundColor: 'var(--bg-panel)',
        borderLeft: railOnRight ? undefined : '1px solid var(--border-default)',
        borderRight: railOnRight ? '1px solid var(--border-default)' : undefined,
      }}
    >
      {!isMobile && resizeHandles('right', agendaEdge)}

      <RightPanel />
    </div>
  );
  const rail = railVisible && <IconRail side={iconRailSide} />;

  return (
    <div
      ref={setShell}
      className={
        isMobile
          ? 'flex flex-col w-screen overflow-hidden'
          : 'flex flex-col h-screen w-screen overflow-hidden'
      }
      style={{
        backgroundColor: 'var(--bg-base)',
        height: isMobile ? 'var(--app-height)' : undefined,
      }}
    >
      {/* Mirrored by DOM order rather than `row-reverse` so Tab still walks
          the chrome in the order it appears on screen. */}
      <div className="flex min-h-0 w-full flex-1 overflow-hidden">
        {!railOnRight && rail}

        <div
          data-testid="app-content-area"
          className="relative flex h-full min-h-0 min-w-0 flex-1 overflow-hidden"
        >
          {railOnRight ? rightPanelColumn : sidebarColumn}

          {/* Center pane: the editor, or the Timeline while it is open */}
          <div
            className="relative flex-1 flex flex-col min-w-0"
            style={{ backgroundColor: 'var(--bg-editor)' }}
          >
            {isTimelineOpen ? (
              <Suspense fallback={null}>
                <TimelineView />
              </Suspense>
            ) : (
              <>
                <Editor />
                {/* The phone always shows the rail, whose buttons are these. */}
                {!isMobile && <EditorNavigation />}
              </>
            )}
          </div>

          {railOnRight ? sidebarColumn : rightPanelColumn}

          <IndexOverlay
            isOpen={activeOverlay === 'index' && indexSummoned}
            onClose={closeOverlay}
          />
          <AgendaOverlay
            isOpen={activeOverlay === 'agenda' && agendaSummoned}
            onClose={closeOverlay}
          />
          {isMobile && (
            <Suspense fallback={null}>
              <TrashPage isOpen={activeOverlay === 'trash'} onClose={closeOverlay} />
            </Suspense>
          )}
        </div>

        {railOnRight && rail}
      </div>
    </div>
  );
}
