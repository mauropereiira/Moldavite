import { renderHook } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { useEdgeSwipeBack } from './useEdgeSwipeBack';
import { isMobilePlatform } from '@/lib/platform';

vi.mock('@/lib/platform', () => ({ isMobilePlatform: vi.fn(() => true) }));

function touch(type: string, target: Element, x: number, y: number, at: number) {
  const event = new Event(type, { bubbles: true });
  const point = { clientX: x, clientY: y };
  Object.defineProperties(event, {
    touches: { value: type === 'touchend' ? [] : [point] },
    changedTouches: { value: [point] },
    timeStamp: { value: at },
  });
  target.dispatchEvent(event);
}

function swipe(target: Element, from: [number, number], to: [number, number], ms = 200) {
  touch('touchstart', target, from[0], from[1], 1000);
  touch('touchend', target, to[0], to[1], 1000 + ms);
}

const onBack = vi.fn();
let page: HTMLDivElement;
beforeEach(() => {
  vi.mocked(isMobilePlatform).mockReturnValue(true);
  onBack.mockClear();
  page = document.createElement('div');
  document.body.append(page);
});
afterEach(() => {
  page.remove();
  window.getSelection()?.removeAllRanges();
});

it('goes back on a quick swipe right from the left edge', () => {
  renderHook(() => useEdgeSwipeBack(true, onBack));
  swipe(page, [6, 400], [160, 410]);
  expect(onBack).toHaveBeenCalledOnce();
});

it('ignores swipes that start inside the page, drift, crawl or go the other way', () => {
  renderHook(() => useEdgeSwipeBack(true, onBack));
  swipe(page, [80, 400], [260, 400]);
  swipe(page, [6, 400], [160, 520]);
  swipe(page, [6, 400], [160, 400], 900);
  swipe(page, [6, 400], [40, 400]);
  swipe(page, [20, 400], [0, 400]);
  expect(onBack).not.toHaveBeenCalled();
});

it('leaves fields, tables, the formatting strip and a text selection alone', () => {
  renderHook(() => useEdgeSwipeBack(true, onBack));
  page.innerHTML =
    '<input /><table><tbody><tr><td>cell</td></tr></tbody></table>' +
    '<div class="mobile-formatting-bar"><button>Bold</button></div>' +
    '<div contenteditable="true">note</div><p>words to select</p>';
  for (const selector of ['input', 'td', '.mobile-formatting-bar button', '[contenteditable]']) {
    swipe(page.querySelector(selector) as HTMLElement, [6, 400], [160, 400]);
  }
  const range = document.createRange();
  range.selectNodeContents(page.querySelector('p') as HTMLElement);
  window.getSelection()?.addRange(range);
  swipe(page, [6, 400], [160, 400]);
  expect(onBack).not.toHaveBeenCalled();
});

it('takes a stack of pages back one at a time', () => {
  const under = vi.fn();
  renderHook(() => useEdgeSwipeBack(true, under));
  const top = renderHook(() => useEdgeSwipeBack(true, onBack));
  swipe(page, [6, 400], [160, 400]);
  expect(onBack).toHaveBeenCalledOnce();
  expect(under).not.toHaveBeenCalled();
  top.unmount();
  swipe(page, [6, 400], [160, 400]);
  expect(under).toHaveBeenCalledOnce();
});

it('does nothing while disabled or on the desktop', () => {
  const { unmount } = renderHook(() => useEdgeSwipeBack(false, onBack));
  swipe(page, [6, 400], [160, 400]);
  unmount();
  vi.mocked(isMobilePlatform).mockReturnValue(false);
  renderHook(() => useEdgeSwipeBack(true, onBack));
  swipe(page, [6, 400], [160, 400]);
  expect(onBack).not.toHaveBeenCalled();
});
