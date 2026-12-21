import { renderHook } from '@testing-library/react';
import type { Editor } from '@tiptap/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { useKeyboardOnTapOnly } from './useKeyboardOnTapOnly';
import { isMobilePlatform } from '@/lib/platform';
import { holdKeyboardDown } from '@/lib/keyboardDown';

vi.mock('@/lib/platform', () => ({ isMobilePlatform: vi.fn(() => true) }));

let note: HTMLDivElement;
const editor = () => ({ isDestroyed: false, view: { dom: note } }) as unknown as Editor;
const quiet = () => note.getAttribute('inputmode') === 'none';

function touch(type: string, x: number, y: number, at: number) {
  const event = new Event(type, { bubbles: true });
  const point = { clientX: x, clientY: y };
  Object.defineProperties(event, {
    touches: { value: type === 'touchstart' ? [point] : [] },
    changedTouches: { value: [point] },
    timeStamp: { value: at },
  });
  note.dispatchEvent(event);
}

beforeEach(() => {
  vi.mocked(isMobilePlatform).mockReturnValue(true);
  note = document.createElement('div');
  note.tabIndex = 0;
  document.body.append(note);
});
afterEach(() => {
  note.remove();
  delete document.documentElement.dataset.keyboard;
});

const focusAt = (at: number) => {
  const event = new Event('focus');
  Object.defineProperty(event, 'timeStamp', { value: at });
  note.dispatchEvent(event);
};

it('lets a long press select without the keyboard', () => {
  renderHook(() => useKeyboardOnTapOnly(editor()));
  touch('touchstart', 100, 300, 1000);
  expect(quiet()).toBe(true);
  // WebKit focuses the note when the press selects a word.
  focusAt(1500);
  touch('touchend', 101, 300, 1900);
  expect(quiet()).toBe(true);
});

it('still does when iOS cancels the touch before it focuses the note', () => {
  renderHook(() => useKeyboardOnTapOnly(editor()));
  touch('touchstart', 100, 300, 1000);
  touch('touchcancel', 100, 300, 1500);
  focusAt(1520);
  expect(quiet()).toBe(true);
});

it('brings the keyboard for a tap, which places the caret on purpose', () => {
  renderHook(() => useKeyboardOnTapOnly(editor()));
  touch('touchstart', 100, 300, 1000);
  touch('touchend', 102, 301, 1120);
  focusAt(1130);
  expect(quiet()).toBe(false);
});

it('brings it for a tap on a note that is already selected', () => {
  renderHook(() => useKeyboardOnTapOnly(editor()));
  touch('touchstart', 100, 300, 1000);
  focusAt(1500);
  touch('touchend', 100, 300, 1900);
  touch('touchstart', 150, 400, 5000);
  touch('touchend', 150, 400, 5100);
  expect(quiet()).toBe(false);
});

it('types as before when the app focuses the note after a scroll', () => {
  renderHook(() => useKeyboardOnTapOnly(editor()));
  touch('touchstart', 100, 600, 1000);
  touch('touchend', 100, 200, 1300);
  focusAt(4000);
  expect(quiet()).toBe(false);
});

it('follows the note to a new element when another note mounts', () => {
  const live = editor();
  renderHook(() => useKeyboardOnTapOnly(live));
  note.remove();
  note = document.createElement('div');
  document.body.append(note);
  (live.view as unknown as { dom: HTMLElement }).dom = note;
  touch('touchstart', 100, 300, 1000);
  expect(quiet()).toBe(true);
});

it('brings it when the note is left, on a hardware key and on a click', () => {
  renderHook(() => useKeyboardOnTapOnly(editor()));
  for (const leave of ['blur', 'keydown', 'click']) {
    touch('touchstart', 100, 300, 1000);
    focusAt(1500);
    touch('touchend', 100, 300, 1900);
    expect(quiet()).toBe(true);
    note.dispatchEvent(new Event(leave, { bubbles: true }));
    expect(quiet()).toBe(false);
  }
});

it('keeps the keyboard down for a tapped image, which holds it for itself', () => {
  renderHook(() => useKeyboardOnTapOnly(editor()));
  touch('touchstart', 100, 300, 1000);
  holdKeyboardDown(note, 'image', true);
  touch('touchend', 100, 300, 1100);
  expect(quiet()).toBe(true);
});

it('leaves a long press alone while the keyboard is already up', () => {
  document.documentElement.dataset.keyboard = 'open';
  renderHook(() => useKeyboardOnTapOnly(editor()));
  touch('touchstart', 100, 300, 1000);
  expect(quiet()).toBe(false);
});

it('does nothing on the desktop', () => {
  vi.mocked(isMobilePlatform).mockReturnValue(false);
  renderHook(() => useKeyboardOnTapOnly(editor()));
  touch('touchstart', 100, 300, 1000);
  expect(quiet()).toBe(false);
});
