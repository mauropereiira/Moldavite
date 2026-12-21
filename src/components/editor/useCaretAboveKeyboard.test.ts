import { renderHook } from '@testing-library/react';
import type { Editor } from '@tiptap/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { useCaretAboveKeyboard } from './useCaretAboveKeyboard';
import { isMobilePlatform } from '@/lib/platform';

vi.mock('@/lib/platform', () => ({ isMobilePlatform: vi.fn(() => true) }));

let viewport: InstanceType<typeof window.EventTarget> & { height: number };
const scrollIntoView = vi.fn();
const fakeEditor = (isFocused: boolean) =>
  ({ isDestroyed: false, isFocused, commands: { scrollIntoView } }) as unknown as Editor;

function resizeTo(height: number) {
  viewport.height = height;
  viewport.dispatchEvent(new Event('resize'));
  vi.runAllTimers();
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['requestAnimationFrame', 'cancelAnimationFrame'] });
  vi.mocked(isMobilePlatform).mockReturnValue(true);
  scrollIntoView.mockClear();
  viewport = Object.assign(new window.EventTarget(), { height: 844 });
  vi.stubGlobal('visualViewport', viewport);
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it('reveals the caret when the keyboard shrinks the viewport under a focused editor', () => {
  renderHook(() => useCaretAboveKeyboard(fakeEditor(true)));
  resizeTo(508);
  expect(scrollIntoView).toHaveBeenCalledOnce();
});

it('leaves the scroll position alone when the keyboard closes or the note is not focused', () => {
  const { unmount } = renderHook(() => useCaretAboveKeyboard(fakeEditor(true)));
  resizeTo(508);
  scrollIntoView.mockClear();
  resizeTo(844);
  expect(scrollIntoView).not.toHaveBeenCalled();
  unmount();

  renderHook(() => useCaretAboveKeyboard(fakeEditor(false)));
  resizeTo(508);
  expect(scrollIntoView).not.toHaveBeenCalled();
});

it('does nothing on the desktop', () => {
  vi.mocked(isMobilePlatform).mockReturnValue(false);
  renderHook(() => useCaretAboveKeyboard(fakeEditor(true)));
  resizeTo(508);
  expect(scrollIntoView).not.toHaveBeenCalled();
});
