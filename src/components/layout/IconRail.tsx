import { useState, type MouseEvent, type ReactNode } from 'react';
import { Calendar, Clock, Network, PanelLeft, Search, Settings, Trash2 } from 'lucide-react';
import {
  type IconRailSide,
  useGraphStore,
  useNoteStore,
  useOverlayStore,
  useQuickSwitcherStore,
  useSettingsStore,
  useTimelineStore,
  useUpdateStore,
} from '@/stores';
import { IconRailTrash } from './IconRailTrash';
import { captureImpactOrigin } from '@/lib/impactOrigin';
import { flushPendingAutosave } from '@/lib/autosaveFlush';
import { CURRENT_PLATFORM, formatShortcut } from '@/lib/shortcuts';
import { isMobilePlatform } from '@/lib/platform';
import { holdKeyboard } from '@/lib/noteTitleFocus';

interface RailButtonProps {
  label: string;
  tooltip: string;
  /**
   * Whether this button *is* the surface currently on screen. Omit it for
   * controls that only open something — one surface must never light up two
   * controls, so a plain shortcut like the monogram carries no active state
   * and no toggle semantics.
   */
  active?: boolean;
  ariaDisabled?: boolean;
  /** Marks the surface this button owns, for surfaces that close on outside clicks. */
  surface?: string;
  onClick: (event: MouseEvent<HTMLButtonElement>) => void;
  children: ReactNode;
}

function RailButton({
  label,
  tooltip,
  active,
  ariaDisabled = false,
  surface,
  onClick,
  children,
}: RailButtonProps) {
  return (
    <button
      type="button"
      className="icon-rail-button"
      data-tooltip={tooltip}
      data-surface={surface}
      data-active={active ? 'true' : undefined}
      aria-label={label}
      aria-pressed={active}
      aria-disabled={ariaDisabled || undefined}
      onClick={onClick}
    >
      {children}
    </button>
  );
}

const iconProps = { size: 18, strokeWidth: 1.25, 'aria-hidden': true } as const;

export function IconRail({ side = 'left' }: { side?: IconRailSide }) {
  const mobile = isMobilePlatform();
  /** A phone has no keyboard shortcuts to announce. */
  const spoken = (name: string, shortcut: string) => {
    if (mobile) return name;
    const keys =
      CURRENT_PLATFORM === 'macos'
        ? shortcut
        : shortcut.replace('Command', 'Ctrl').replace('Option', 'Alt');
    return `${name} (${keys})`;
  };
  const indexMode = useSettingsStore((state) => state.indexMode);
  const agendaMode = useSettingsStore((state) => state.agendaMode);
  const isSettingsOpen = useSettingsStore((state) => state.isSettingsOpen);
  const setIsSettingsOpen = useSettingsStore((state) => state.setIsSettingsOpen);
  /**
   * The rail sits above the Settings scrim so its Settings button can stay lit
   * while the sheet is up. Every other rail destination replaces Settings, the
   * way picking another tab would; otherwise the action runs underneath the
   * sheet and the click looks like it did nothing (#121).
   */
  const leaveSettings = () => setIsSettingsOpen(false);
  const {
    activeOverlay,
    isSidebarHidden,
    isRightPanelHidden,
    foldedByWidth,
    toggleIndex,
    toggleAgenda,
  } = useOverlayStore();
  const isFolded = foldedByWidth !== null;
  const quickSwitcherOpen = useQuickSwitcherStore((state) => state.isOpen);
  const toggleQuickSwitcher = useQuickSwitcherStore((state) => state.toggle);
  const graphOpen = useGraphStore((state) => state.isOpen);
  const toggleGraph = useGraphStore((state) => state.toggle);
  const timelineOpen = useTimelineStore((state) => state.isOpen);
  const toggleTimeline = useTimelineStore((state) => state.toggle);
  const availableVersion = useUpdateStore((state) => state.availableVersion);
  const activeTabId = useNoteStore((state) => state.activeTabId);
  const deactivateNote = useNoteStore((state) => state.deactivateNote);
  const [trashAnchor, setTrashAnchor] = useState<HTMLButtonElement | null>(null);
  const [trashPopoverOpen, setTrashPopoverOpen] = useState(false);
  const trashOpen = mobile ? activeOverlay === 'trash' : trashPopoverOpen;

  const indexOpen = activeOverlay === 'index' || (indexMode === 'pinned' && !isSidebarHidden);
  const agendaOpen = activeOverlay === 'agenda' || (agendaMode === 'pinned' && !isRightPanelHidden);
  /** Phone Settings covers every page, so only its own button is lit. */
  const covered = mobile && isSettingsOpen;

  const handleIndex = (event: MouseEvent<HTMLButtonElement>) => {
    if (indexMode === 'off') return;
    leaveSettings();
    if ((indexMode === 'overlay' || isFolded) && activeOverlay !== 'index') {
      captureImpactOrigin(event.currentTarget);
    }
    toggleIndex(indexMode === 'pinned');
  };

  const handleHome = async () => {
    leaveSettings();
    if (activeOverlay === null && activeTabId === null) return;

    await flushPendingAutosave();
    useOverlayStore.getState().closeOverlay();
    deactivateNote();
  };

  const handleAgenda = (event: MouseEvent<HTMLButtonElement>) => {
    if (agendaMode === 'off') return;
    leaveSettings();
    if ((agendaMode === 'overlay' || isFolded) && activeOverlay !== 'agenda') {
      captureImpactOrigin(event.currentTarget);
    }
    toggleAgenda(agendaMode === 'pinned');
  };

  const handleQuickSwitcher = (event: MouseEvent<HTMLButtonElement>) => {
    leaveSettings();
    if (!quickSwitcherOpen) {
      captureImpactOrigin(event.currentTarget);
      // The search field mounts after this tap, too late for iOS to raise the keyboard.
      if (mobile) holdKeyboard();
    }
    toggleQuickSwitcher();
  };

  const handleTrash = (event: MouseEvent<HTMLButtonElement>) => {
    leaveSettings();
    if (mobile) {
      useOverlayStore.getState().toggleSurface('trash');
      return;
    }
    setTrashAnchor(event.currentTarget);
    setTrashPopoverOpen((open) => !open);
  };

  return (
    <aside
      className="icon-rail flex h-full flex-shrink-0 flex-col items-center"
      aria-label="App navigation"
      data-side={side}
      style={{
        position: 'relative',
        zIndex: 'var(--z-rail)',
        width: '48px',
        userSelect: 'none',
        WebkitUserSelect: 'none',
        backgroundColor: 'var(--bg-sidebar)',
        borderLeft: side === 'right' ? '1px solid var(--border-default)' : undefined,
        borderRight: side === 'right' ? undefined : '1px solid var(--border-default)',
      }}
    >
      <div className="flex w-full flex-col items-center pt-3">
        {/* The brand mark returns to the welcome screen; open tabs stay available. */}
        <RailButton label="Home" tooltip="Home" onClick={() => void handleHome()}>
          <span className="icon-rail-monogram" aria-hidden="true" />
        </RailButton>

        <div
          aria-hidden="true"
          className="icon-rail-divider my-2"
          style={{ width: '24px', borderTop: '1px solid var(--border-default)' }}
        />

        <nav className="flex w-full flex-col items-center" aria-label="Navigation surfaces">
          <RailButton
            label={spoken('Index', 'Command Backslash')}
            tooltip={`Index · ${formatShortcut('⌘\\')}`}
            active={!covered && indexOpen}
            ariaDisabled={indexMode === 'off'}
            onClick={handleIndex}
          >
            <PanelLeft {...iconProps} />
          </RailButton>
          <RailButton
            label={spoken('Search', 'Command P')}
            tooltip={`Search · ${formatShortcut('⌘P')}`}
            surface="search"
            active={!covered && quickSwitcherOpen}
            onClick={handleQuickSwitcher}
          >
            <Search {...iconProps} />
          </RailButton>
          <RailButton
            label={spoken('Agenda', 'Command Option Backslash')}
            tooltip={`Agenda · ${formatShortcut('⌘⌥\\')}`}
            active={!covered && agendaOpen}
            ariaDisabled={agendaMode === 'off'}
            onClick={handleAgenda}
          >
            <Calendar {...iconProps} />
          </RailButton>
          <RailButton
            label={spoken('Graph', 'Command Shift G')}
            tooltip={`Graph · ${formatShortcut('⌘⇧G')}`}
            active={!covered && graphOpen}
            onClick={() => {
              leaveSettings();
              toggleGraph();
            }}
          >
            <Network {...iconProps} />
          </RailButton>
          <RailButton
            label="Timeline"
            tooltip="Timeline"
            active={!covered && timelineOpen}
            onClick={() => {
              leaveSettings();
              toggleTimeline();
            }}
          >
            <Clock {...iconProps} />
          </RailButton>
        </nav>
      </div>

      <div className="mt-auto flex w-full flex-col items-center pb-3">
        <RailButton
          label={
            availableVersion
              ? spoken('Settings — update available', 'Command Comma')
              : spoken('Settings', 'Command Comma')
          }
          tooltip={
            availableVersion
              ? `Settings · Update ${availableVersion} available · ${formatShortcut('⌘,')}`
              : `Settings · ${formatShortcut('⌘,')}`
          }
          active={isSettingsOpen}
          onClick={() => {
            if (!mobile) {
              setIsSettingsOpen(true);
              return;
            }
            // On a phone the button walks back the way it came: a section
            // returns to the list, the list closes Settings.
            const { settingsSection, setSettingsSection } = useSettingsStore.getState();
            if (!isSettingsOpen) setIsSettingsOpen(true);
            else if (settingsSection !== null) setSettingsSection(null);
            else setIsSettingsOpen(false);
          }}
        >
          <span style={{ position: 'relative', display: 'inline-flex' }}>
            <Settings {...iconProps} />
            {availableVersion && (
              <span
                aria-hidden="true"
                data-testid="settings-update-indicator"
                style={{
                  position: 'absolute',
                  top: '-3px',
                  right: '-5px',
                  width: '5px',
                  height: '5px',
                  borderRadius: '50%',
                  backgroundColor: 'var(--update-dot)',
                  pointerEvents: 'none',
                }}
              />
            )}
          </span>
        </RailButton>
        <RailButton
          label="Trash"
          tooltip="Trash"
          active={!covered && trashOpen}
          onClick={handleTrash}
        >
          <Trash2 {...iconProps} />
        </RailButton>
      </div>

      {!mobile && trashPopoverOpen && trashAnchor && (
        <IconRailTrash anchor={trashAnchor} onClose={() => setTrashPopoverOpen(false)} />
      )}
    </aside>
  );
}
