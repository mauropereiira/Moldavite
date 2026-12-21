import { useEffect } from 'react';
import type { Editor } from '@tiptap/react';
import { isMobilePlatform } from '@/lib/platform';
import { holdKeyboardDown } from '@/lib/keyboardDown';

const TAP_MS = 350;
const TAP_SLOP = 10;
const PRESS_FOCUS_MS = 500;
const READING = 'reading';
const TYPED = new Set(['insertText', 'insertReplacementText', 'insertCompositionText']);

/**
 * Keeps the iOS keyboard down while someone is only reading.
 *
 * A long press selects a word, and selecting inside an editable element
 * focuses it, so the keyboard came up and the note jumped. `inputmode="none"`
 * lets WebKit focus the note and show the selection handles and menu without
 * a keyboard, and WebKit re-reads the attribute on a focused element, so
 * removing it brings the keyboard without a blur.
 *
 * The attribute goes on when a touch starts with the keyboard down and comes
 * off again if the touch turns out to be a tap, which is how the caret is
 * placed on purpose. iOS cancels the touch when its own selection gesture
 * takes over, so a cancelled touch says nothing; what tells a long press from
 * the app's own focus (a new note, Return in the title) is that its focus
 * arrives during the press or just after it. Any other focus types as before.
 * A key press takes it off too, so a hardware keyboard is never in the way,
 * and so does text that arrives without one.
 *
 * Measured in Safari on the iOS 27.2 simulator: iOS swallows the first tap
 * after a selection to dismiss it (a click with no touchend), and the tap
 * after that brings the keyboard. Blurring and refocusing in that first tap,
 * or passing focus through a stand-in field, did not bring it sooner.
 */
export function useKeyboardOnTapOnly(editor: Editor | null): void {
  useEffect(() => {
    if (!editor || !isMobilePlatform()) return;
    let from: { x: number; y: number; at: number } | null = null;
    let pressEnded = -Infinity;
    // The note's element is made when a note mounts and replaced on every
    // switch, so it is looked up per event, never kept.
    const inNote = (event: Event) => {
      const note = noteElement(editor);
      return note !== null && event.target instanceof Node && note.contains(event.target);
    };

    const begin = (event: globalThis.TouchEvent) => {
      from = null;
      if (event.touches.length !== 1 || !inNote(event)) return;
      const touch = event.touches[0];
      from = { x: touch.clientX, y: touch.clientY, at: event.timeStamp };
      if (document.documentElement.dataset.keyboard !== 'open') {
        const note = noteElement(editor);
        if (note) holdKeyboardDown(note, READING, true);
      }
    };
    const end = (event: globalThis.TouchEvent) => {
      const start = from;
      from = null;
      if (start === null) return;
      pressEnded = event.timeStamp;
      const touch = event.changedTouches[0];
      const tapped =
        event.type === 'touchend' &&
        touch !== undefined &&
        event.timeStamp - start.at < TAP_MS &&
        Math.abs(touch.clientX - start.x) < TAP_SLOP &&
        Math.abs(touch.clientY - start.y) < TAP_SLOP;
      if (tapped) summonKeyboard(editor);
    };
    const focused = (event: Event) => {
      if (event.target !== noteElement(editor)) return;
      const byPress = from !== null || event.timeStamp - pressEnded < PRESS_FOCUS_MS;
      if (!byPress) summonKeyboard(editor);
    };
    const release = (event: Event) => {
      if (inNote(event)) summonKeyboard(editor);
    };
    // Dictation and Scribble write with no key press.
    const written = (event: Event) => {
      if (event instanceof window.InputEvent && TYPED.has(event.inputType)) release(event);
    };

    const options = { capture: true, passive: true };
    document.addEventListener('touchstart', begin, options);
    document.addEventListener('touchend', end, options);
    document.addEventListener('touchcancel', end, options);
    document.addEventListener('focus', focused, true);
    document.addEventListener('blur', release, true);
    document.addEventListener('keydown', release, true);
    document.addEventListener('click', release, true);
    document.addEventListener('beforeinput', written, true);
    return () => {
      document.removeEventListener('touchstart', begin, true);
      document.removeEventListener('touchend', end, true);
      document.removeEventListener('touchcancel', end, true);
      document.removeEventListener('focus', focused, true);
      document.removeEventListener('blur', release, true);
      document.removeEventListener('keydown', release, true);
      document.removeEventListener('click', release, true);
      document.removeEventListener('beforeinput', written, true);
      summonKeyboard(editor);
    };
  }, [editor]);
}

/** The note's editable element, or null while no note is mounted. */
function noteElement(editor: Editor): HTMLElement | null {
  if (editor.isDestroyed) return null;
  const element: unknown = editor.view?.dom;
  return element instanceof HTMLElement ? element : null;
}

/** Lets the keyboard come up for a note that was being read. */
export function summonKeyboard(editor: Editor): void {
  const note = noteElement(editor);
  if (note) holdKeyboardDown(note, READING, false);
}
