/**
 * Modal focus containment and restoration.
 * While active, Tab navigation stays inside the supplied element; cleanup always
 * removes the capture listener and restores the element focused before
 * activation, unless focus has since moved outside the element.
 */

import { useEffect } from 'react';
import { isMobilePlatform } from '@/lib/platform';
import { isHoldingKeyboard } from '@/lib/noteTitleFocus';

const FOCUSABLE =
  'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

const traps: HTMLElement[] = [];

/**
 * Trap keyboard focus inside `ref` while `active`. On activation, focus moves
 * to the first focusable descendant (or the container) unless a descendant
 * already has it. Tab/Shift+Tab cycle
 * within the container. On deactivation/unmount, focus still inside the
 * container (or lost with it) returns to whatever was focused before.
 */
export function useFocusTrap(ref: React.RefObject<HTMLElement | null>, active: boolean): void {
  useEffect(() => {
    if (!active) return;
    const container = ref.current;
    if (!container) return;

    const previouslyFocused = document.activeElement as HTMLElement | null;
    traps.push(container);

    const focusFirst = () => {
      // A text field that took focus as the dialog mounted keeps it. On a
      // phone that focus, made inside the opening tap, is what raised the
      // keyboard; moving it would drop the keyboard again.
      const current = document.activeElement;
      if (
        (current instanceof HTMLInputElement || current instanceof HTMLTextAreaElement) &&
        container.contains(current)
      ) {
        return;
      }
      // On a phone there is no Tab key to serve; landing focus on the first
      // button only paints a focus ring on the close control of every page.
      if (isMobilePlatform()) {
        // Taking focus from the stand-in before the dialog's field does drops the keyboard.
        if (isHoldingKeyboard()) return;
        container.focus({ preventScroll: true });
        return;
      }
      // A control the dialog focused itself keeps it: a destructive
      // confirmation starts on Cancel, not on whichever button comes first.
      if (current && current !== container && container.contains(current)) return;
      const focusables = container.querySelectorAll<HTMLElement>(FOCUSABLE);
      (focusables.length ? focusables[0] : container).focus();
    };
    const raf = requestAnimationFrame(focusFirst);

    const showing = (el: HTMLElement) => {
      for (
        let node: HTMLElement | null = el;
        node && node !== container;
        node = node.parentElement
      ) {
        if (getComputedStyle(node).display === 'none') return false;
      }
      return getComputedStyle(el).visibility !== 'hidden';
    };

    // WebKit's own Tab skips buttons unless macOS keyboard navigation is on,
    // so the trap moves the focus itself rather than only catching the ends.
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key !== 'Tab' || e.metaKey || e.ctrlKey) return;
      if (traps[traps.length - 1] !== container) return;
      const activeEl = document.activeElement;
      if (activeEl && activeEl !== document.body && !container.contains(activeEl)) return;
      const focusables = Array.from(container.querySelectorAll<HTMLElement>(FOCUSABLE)).filter(
        showing
      );
      if (focusables.length === 0) return;
      const at = focusables.indexOf(activeEl as HTMLElement);
      const next = e.shiftKey
        ? at <= 0
          ? focusables.length - 1
          : at - 1
        : (at + 1) % focusables.length;
      e.preventDefault();
      focusables[next].focus();
    };
    document.addEventListener('keydown', handleKeyDown, true);

    return () => {
      cancelAnimationFrame(raf);
      traps.splice(traps.indexOf(container), 1);
      document.removeEventListener('keydown', handleKeyDown, true);
      // Focus an action has already moved elsewhere stays there: a new note
      // created from the phone's Index hands its title the focus, and taking
      // it back would drop the keyboard it raised.
      const current = document.activeElement;
      if (!current || current === document.body || container.contains(current)) {
        previouslyFocused?.focus?.();
      }
    };
  }, [ref, active]);
}
