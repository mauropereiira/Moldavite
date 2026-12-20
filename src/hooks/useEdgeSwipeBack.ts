import { useEffect, useRef } from 'react';
import { isMobilePlatform } from '@/lib/platform';

const EDGE = 24;
const MIN_TRAVEL = 70;
const MAX_DRIFT = 50;
const MAX_DURATION = 600;

// Pages stack (Settings over the Index); one swipe goes back one page.
const pages: symbol[] = [];

/**
 * iOS's back gesture for a page: a quick swipe right that starts at the
 * screen's left edge calls `onBack`.
 *
 * Only a touch that starts in the edge band counts, which leaves sideways
 * scrolling inside the page (tables, the formatting strip) alone. A touch that
 * starts in a text field or the note, or while text is selected, is left to
 * the caret and the selection handles.
 */
export function useEdgeSwipeBack(enabled: boolean, onBack: () => void): void {
  const back = useRef(onBack);
  useEffect(() => {
    back.current = onBack;
  });

  useEffect(() => {
    if (!enabled || !isMobilePlatform()) return;
    const page = Symbol('page');
    pages.push(page);
    let start: { x: number; y: number; at: number } | null = null;

    const begin = (event: globalThis.TouchEvent) => {
      start = null;
      if (event.touches.length !== 1) return;
      const touch = event.touches[0];
      const target = event.target as Element | null;
      if (touch.clientX > EDGE) return;
      if (target?.closest?.('input, textarea, select, [contenteditable="true"], table')) return;
      if (target?.closest?.('.mobile-formatting-bar, .modal-backdrop-dark')) return;
      const selection = window.getSelection?.();
      if (selection && !selection.isCollapsed) return;
      start = { x: touch.clientX, y: touch.clientY, at: event.timeStamp };
    };
    const cancel = () => {
      start = null;
    };
    const end = (event: globalThis.TouchEvent) => {
      const from = start;
      start = null;
      const touch = event.changedTouches[0];
      if (!from || !touch || pages[pages.length - 1] !== page) return;
      if (event.timeStamp - from.at > MAX_DURATION) return;
      if (touch.clientX - from.x < MIN_TRAVEL) return;
      if (Math.abs(touch.clientY - from.y) > MAX_DRIFT) return;
      back.current();
    };

    document.addEventListener('touchstart', begin, { passive: true });
    document.addEventListener('touchend', end, { passive: true });
    document.addEventListener('touchcancel', cancel, { passive: true });
    return () => {
      pages.splice(pages.indexOf(page), 1);
      document.removeEventListener('touchstart', begin);
      document.removeEventListener('touchend', end);
      document.removeEventListener('touchcancel', cancel);
    };
  }, [enabled]);
}
