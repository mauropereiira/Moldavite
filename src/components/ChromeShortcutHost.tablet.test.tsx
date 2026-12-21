import { fireEvent, render } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { useOverlayStore, useSettingsStore } from '@/stores';
import { ChromeShortcutHost } from './ChromeShortcutHost';

const looseFiles = vi.hoisted(() => ({ openFileWithDialog: vi.fn() }));
vi.mock('@/lib/looseFiles', () => looseFiles);

vi.mock('@/lib/platform', async (original) => ({
  ...(await original<typeof import('@/lib/platform')>()),
  isMobilePlatform: () => true,
}));

beforeEach(() => {
  vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue(
    'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15'
  );
  useSettingsStore.getState().resetToDefaults();
  useOverlayStore.setState({ activeOverlay: null, isSidebarHidden: false });
});
afterEach(() => vi.restoreAllMocks());

const findInIndex = () => {
  const focused = vi.fn();
  window.addEventListener('moldavite:focus-index-search', focused);
  fireEvent.keyDown(window, { key: 'f', code: 'KeyF', metaKey: true });
  window.removeEventListener('moldavite:focus-index-search', focused);
  return focused;
};

it('focuses the Index search from a hardware keyboard while the iPad pins the Index', () => {
  useSettingsStore.setState({ indexMode: 'pinned' });
  render(<ChromeShortcutHost />);
  expect(findInIndex()).toHaveBeenCalledOnce();
});

it('leaves the shortcut alone on a phone, where the Index is a page', () => {
  useSettingsStore.setState({ indexMode: 'overlay' });
  render(<ChromeShortcutHost />);
  expect(findInIndex()).not.toHaveBeenCalled();
});

it('never opens the desktop file dialog from ⌘O on iPhone or iPad', () => {
  render(<ChromeShortcutHost />);
  fireEvent.keyDown(window, { key: 'o', code: 'KeyO', metaKey: true });
  expect(looseFiles.openFileWithDialog).not.toHaveBeenCalled();
});
