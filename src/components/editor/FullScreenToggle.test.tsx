import { fireEvent, render, screen } from '@testing-library/react';
import { beforeEach, expect, it, vi } from 'vitest';
import { useSettingsStore } from '@/stores';
import { isMobilePlatform } from '@/lib/platform';
import { FullScreenToggle } from './FullScreenToggle';

vi.mock('@/lib/platform', () => ({ isMobilePlatform: vi.fn(() => true) }));

beforeEach(() => {
  localStorage.clear();
  vi.mocked(isMobilePlatform).mockReturnValue(true);
  useSettingsStore.getState().resetToDefaults();
});

it('hides the sidebar, brings it back, and remembers the choice', () => {
  render(<FullScreenToggle />);
  fireEvent.click(screen.getByRole('button', { name: 'Hide sidebar' }));
  expect(useSettingsStore.getState().noteFullScreen).toBe(true);
  const stored = localStorage.getItem(useSettingsStore.persist.getOptions().name ?? '');
  expect(JSON.parse(stored ?? '{}').state).toMatchObject({ noteFullScreen: true });

  // The label says what a tap does; a pressed state beside it read as
  // "Show sidebar, selected" in VoiceOver.
  const show = screen.getByRole('button', { name: 'Show sidebar' });
  expect(show).not.toHaveAttribute('aria-pressed');
  fireEvent.click(show);
  expect(useSettingsStore.getState().noteFullScreen).toBe(false);
});

it('sits on the side the rail is on and never takes focus from the note', () => {
  useSettingsStore.setState({ iconRailSide: 'right' });
  render(<FullScreenToggle />);
  const button = screen.getByRole('button', { name: 'Hide sidebar' });
  expect(button).toHaveAttribute('data-side', 'right');
  expect(fireEvent.mouseDown(button)).toBe(false);
});

it('is not on the desktop, which has focus mode', () => {
  vi.mocked(isMobilePlatform).mockReturnValue(false);
  const { container } = render(<FullScreenToggle />);
  expect(container).toBeEmptyDOMElement();
});
