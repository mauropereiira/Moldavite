import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, expect, it, vi } from 'vitest';
import { AboutSection } from '@/components/settings/sections/AboutSection';
import { WhatsNewModal } from '@/components/updates/WhatsNewModal';
import { useLaunchContextStore } from '@/lib/launchContext';
import { useSettingsStore } from '@/stores/settingsStore';
import { useWhatsNewStore } from '@/stores/whatsNewStore';

const ENTRY = { version: '2.13.0', date: '2026-12-21', groups: [] };

const changelog = vi.hoisted(() => ({ loads: 0, getReleaseNotes: vi.fn() }));

vi.mock('@/lib/releaseNotes', () => {
  changelog.loads += 1;
  return { getReleaseNotes: changelog.getReleaseNotes };
});
vi.mock('@tauri-apps/api/app', () => ({
  getVersion: async () => '2.13.0',
  getBundleType: async () => 'app',
}));
vi.mock('@tauri-apps/plugin-shell', () => ({ open: vi.fn() }));
vi.mock('@tauri-apps/plugin-updater', () => ({ check: vi.fn(async () => null) }));
vi.mock('@tauri-apps/plugin-process', () => ({ relaunch: vi.fn() }));

beforeEach(() => {
  localStorage.clear();
  changelog.getReleaseNotes.mockReset();
  changelog.getReleaseNotes.mockReturnValue(ENTRY);
  useLaunchContextStore.setState({ ready: true, launchedWithFile: false });
  useSettingsStore.setState({ hasSeenAppOnboarding: true, lastSeenOnboardingVersion: 99 });
  useWhatsNewStore.setState({ lastSeenVersion: '2.13.0', isOpen: false, entry: null });
});

it('reads the changelog only when the release notes are needed', async () => {
  render(<WhatsNewModal />);
  render(<AboutSection />);
  await screen.findByText(/^2\.13\.0/);
  expect(changelog.loads).toBe(0);

  fireEvent.click(screen.getByRole('button', { name: "What's new" }));
  await waitFor(() => expect(useWhatsNewStore.getState().entry).toBe(ENTRY));
  expect(changelog.getReleaseNotes).toHaveBeenCalledWith('2.13.0');
  expect(useWhatsNewStore.getState().isOpen).toBe(true);
  expect(changelog.loads).toBe(1);
});

it('still opens the notes once after an upgrade', async () => {
  useWhatsNewStore.setState({ lastSeenVersion: '2.12.0' });
  render(<WhatsNewModal />);
  expect(await screen.findByRole('dialog')).toBeInTheDocument();
  expect(useWhatsNewStore.getState().lastSeenVersion).toBe('2.13.0');
});

it('records the version but opens nothing when this release has no notes', async () => {
  changelog.getReleaseNotes.mockReturnValue(null);
  useWhatsNewStore.setState({ lastSeenVersion: '2.12.0' });
  render(<WhatsNewModal />);
  await waitFor(() => expect(useWhatsNewStore.getState().lastSeenVersion).toBe('2.13.0'));
  expect(changelog.getReleaseNotes).toHaveBeenCalledWith('2.13.0');
  expect(screen.queryByRole('dialog')).toBeNull();
});
