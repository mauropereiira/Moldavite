import { useState, type CSSProperties } from 'react';
import { createPortal } from 'react-dom';
import { DialogSurface } from '@/components/ui/DialogSurface';
import { CloseButton } from '@/components/ui/CloseButton';
import { format } from 'date-fns';
import { open } from '@tauri-apps/plugin-shell';
import { safeInvoke as invoke } from '@/lib/ipc';
import { isMobilePlatform } from '@/lib/platform';
import type { CalendarEvent } from '@/types';
import { eventLayoutForDay } from './timeLayout';

const HOUR_HEIGHT = 60; // pixels per hour
const TOOLTIP_WIDTH = 280;
const TOOLTIP_HEIGHT = 240;
const TOOLTIP_GAP = 8;
const EVENT_WASH_ALPHA = 0.09;
const EVENT_WASH_HOVER_ALPHA = 0.14;

// The phone grants the webview no shell permissions, so it uses the native opener.
async function openEventUrl(url: string) {
  if (!url) return;
  try {
    await (isMobilePlatform() ? invoke('open_external_link', { url }) : open(url));
  } catch (error) {
    console.error('[EventBlock] Failed to open event link:', error);
  }
}

function tooltipPosition(anchor: DOMRect): CSSProperties {
  const width = Math.min(TOOLTIP_WIDTH, window.innerWidth - 2 * TOOLTIP_GAP);
  const maxHeight = Math.min(TOOLTIP_HEIGHT, window.innerHeight - 2 * TOOLTIP_GAP);
  const fitsRight = anchor.right + width + 2 * TOOLTIP_GAP <= window.innerWidth;
  return {
    width,
    maxHeight,
    left: fitsRight
      ? anchor.right + TOOLTIP_GAP
      : Math.max(TOOLTIP_GAP, anchor.left - width - TOOLTIP_GAP),
    top: Math.max(TOOLTIP_GAP, Math.min(anchor.top, window.innerHeight - maxHeight - TOOLTIP_GAP)),
  };
}

function sourceColorWash(sourceColor: string, alpha: number, fallback: string): string {
  let resolvedColor = sourceColor.trim();
  const variable = /^var\((--[a-zA-Z0-9-]+)\)$/.exec(resolvedColor);

  if (variable && typeof window !== 'undefined') {
    resolvedColor = window
      .getComputedStyle(document.documentElement)
      .getPropertyValue(variable[1])
      .trim();
  }

  const hex = /^#([0-9a-fA-F]{2})([0-9a-fA-F]{2})([0-9a-fA-F]{2})$/.exec(resolvedColor);
  if (!hex) return fallback;

  const [, red, green, blue] = hex;
  return `rgba(${Number.parseInt(red, 16)}, ${Number.parseInt(green, 16)}, ${Number.parseInt(blue, 16)}, ${alpha})`;
}

interface EventBlockProps {
  event: CalendarEvent;
  columnIndex: number;
  totalColumns: number;
  index?: number;
  dayStart?: Date;
  dayEnd?: Date;
}

export function EventBlock({
  event,
  columnIndex,
  totalColumns,
  index = 0,
  dayStart,
  dayEnd,
}: EventBlockProps) {
  const [anchor, setAnchor] = useState<DOMRect | null>(null);

  const mobile = isMobilePlatform();
  const [detailsOpen, setDetailsOpen] = useState(false);
  const handleClick = () => (mobile || !event.url ? setDetailsOpen(true) : openEventUrl(event.url));

  // Position by elapsed instants and clip to the displayed local day. Wall
  // clock fields collide during a fall-back hour and go negative overnight.
  const layout = eventLayoutForDay(event, HOUR_HEIGHT, dayStart, dayEnd);
  if (!layout) return null;
  const { start, end, top: topPosition, height } = layout;

  const width = `calc((100% - 60px - ${(totalColumns - 1) * 2}px) / ${totalColumns})`;
  const left = `calc(60px + ${columnIndex} * ((100% - 60px) / ${totalColumns}) + ${columnIndex * 2}px)`;

  const timeDisplay = `${format(start, 'HH:mm')} - ${format(end, 'HH:mm')}`;

  const sourceColor = event.calendarColor || 'var(--calendar-google)';
  const wash = sourceColorWash(
    sourceColor,
    anchor ? EVENT_WASH_HOVER_ALPHA : EVENT_WASH_ALPHA,
    anchor ? 'var(--active-overlay)' : 'var(--hover-overlay)'
  );

  return (
    <div
      className="absolute event-item-enter cursor-pointer"
      style={
        {
          top: `${topPosition}px`,
          height: `${height}px`,
          left,
          width,
          backgroundColor: wash,
          borderTop: '1px solid var(--border-muted)',
          borderBottom: '1px solid var(--border-muted)',
          '--index': Math.min(index, 10),
        } as CSSProperties
      }
      onClick={handleClick}
      role="button"
      tabIndex={0}
      onKeyDown={(e) => {
        if (e.target === e.currentTarget && (e.key === 'Enter' || e.key === ' ')) {
          e.preventDefault();
          void handleClick();
        }
      }}
      onMouseEnter={(e) => setAnchor(e.currentTarget.getBoundingClientRect())}
      onMouseLeave={() => setAnchor(null)}
    >
      <span
        className="absolute"
        style={{ top: 0, bottom: 0, left: 0, width: '2px', backgroundColor: sourceColor }}
        aria-hidden="true"
      />

      <div className="relative flex h-full min-w-0 items-start overflow-hidden py-1 pl-2 pr-1">
        <div className="min-w-0 flex-1">
          <div className="flex min-w-0 items-baseline gap-1.5">
            <span
              className="event-title min-w-0 flex-1 truncate text-xs leading-tight"
              style={{
                color: anchor ? 'var(--text-primary)' : 'var(--text-secondary)',
              }}
            >
              {event.title}
            </span>
            <span
              className="flex-shrink-0 text-[10px] leading-tight"
              style={{ color: 'var(--text-muted)' }}
            >
              {format(start, 'HH:mm')}
            </span>
          </div>

          {event.location && height > 40 && (
            <div
              className="mt-0.5 truncate text-[10px] leading-tight"
              style={{ color: 'var(--text-muted)' }}
            >
              {event.location}
            </div>
          )}
        </div>
      </div>

      {anchor &&
        !mobile &&
        !detailsOpen &&
        createPortal(
          <div
            role="tooltip"
            className="fixed pointer-events-none z-[var(--z-notice)] p-3 break-words modal-content-enter"
            style={{
              ...tooltipPosition(anchor),
              overflow: 'hidden',
              backgroundColor: 'var(--bg-elevated)',
              border: '1px solid var(--border-muted)',
            }}
          >
            <div className="flex items-start gap-2">
              <span
                className="mt-1.5 h-1.5 w-1.5 flex-shrink-0"
                style={{ backgroundColor: sourceColor }}
                aria-hidden="true"
              />
              <div className="min-w-0">
                <div className="text-sm" style={{ color: 'var(--text-secondary)' }}>
                  {event.title}
                </div>
                <div className="text-[10px]" style={{ color: 'var(--text-muted)' }}>
                  {timeDisplay}
                </div>
              </div>
            </div>
            {event.location && (
              <div className="mt-1 text-[10px]" style={{ color: 'var(--text-muted)' }}>
                Location: {event.location}
              </div>
            )}
            {event.notes && (
              <div
                className="mt-2 pt-2 text-xs line-clamp-3"
                style={{
                  borderTop: '1px solid var(--border-muted)',
                  color: 'var(--text-secondary)',
                }}
              >
                {event.notes}
              </div>
            )}
            {event.url && (
              <div
                className="mt-2 inline-block text-[10px]"
                style={{ color: 'var(--text-primary)', borderBottom: '1px solid currentColor' }}
              >
                Open in calendar
              </div>
            )}
          </div>,
          document.body
        )}
      {detailsOpen &&
        createPortal(
          <div
            className="fixed inset-0 modal-backdrop-dark flex items-center justify-center z-[var(--z-dialog)] p-4"
            onClick={(e) => {
              e.stopPropagation();
              setDetailsOpen(false);
            }}
          >
            <DialogSurface
              aria-label={event.title}
              onEscape={() => setDetailsOpen(false)}
              onClick={(e) => e.stopPropagation()}
              className="modal-elevated grid grid-rows-[auto_minmax(0,1fr)] p-4 w-full max-w-sm break-words"
              style={{ maxHeight: 'calc(var(--app-height, 100vh) - 2rem)', overflowY: 'hidden' }}
            >
              <div className="dialog-head">
                <h3 className="text-sm min-w-0 max-h-[30vh] overflow-y-auto">{event.title}</h3>
                <CloseButton onClick={() => setDetailsOpen(false)} label="Close event details" />
              </div>
              <div className="min-h-0 overflow-y-auto" tabIndex={0}>
                <p className="text-xs mt-2">{timeDisplay}</p>
                {event.location && <p className="text-xs mt-2">Location: {event.location}</p>}
                {event.notes && <p className="text-xs mt-2 whitespace-pre-wrap">{event.notes}</p>}
                {event.url && (
                  <button className="btn mt-3" onClick={() => void openEventUrl(event.url)}>
                    Open in calendar
                  </button>
                )}
              </div>
            </DialogSurface>
          </div>,
          document.body
        )}
    </div>
  );
}

interface AllDayEventProps {
  event: CalendarEvent;
  index?: number;
}

export function AllDayEvent({ event, index = 0 }: AllDayEventProps) {
  const [isHovered, setIsHovered] = useState(false);

  const handleClick = () => openEventUrl(event.url);

  const sourceColor = event.calendarColor || 'var(--calendar-google)';
  const wash = sourceColorWash(
    sourceColor,
    isHovered ? EVENT_WASH_HOVER_ALPHA : EVENT_WASH_ALPHA,
    isHovered ? 'var(--active-overlay)' : 'var(--hover-overlay)'
  );

  return (
    <div
      className={`event-item-enter relative flex min-h-8 items-start py-2 pl-2 ${event.url ? 'cursor-pointer' : ''}`}
      style={
        {
          backgroundColor: wash,
          borderTop: '1px solid var(--border-muted)',
          borderBottom: '1px solid var(--border-muted)',
          '--index': Math.min(index, 10),
        } as CSSProperties
      }
      onClick={handleClick}
      role={event.url ? 'button' : undefined}
      tabIndex={event.url ? 0 : undefined}
      onKeyDown={(e) => {
        if (event.url && (e.key === 'Enter' || e.key === ' ')) {
          e.preventDefault();
          void handleClick();
        }
      }}
      onMouseEnter={() => setIsHovered(true)}
      onMouseLeave={() => setIsHovered(false)}
    >
      <span
        className="absolute"
        style={{ top: 0, bottom: 0, left: 0, width: '2px', backgroundColor: sourceColor }}
        aria-hidden="true"
      />
      <span className="min-w-0 flex-1">
        <span
          className="event-title block truncate text-xs"
          style={{ color: isHovered ? 'var(--text-primary)' : 'var(--text-secondary)' }}
        >
          {event.title}
        </span>
        <span className="block truncate text-[10px]" style={{ color: 'var(--text-muted)' }}>
          {event.location || 'All day'}
        </span>
      </span>
    </div>
  );
}
