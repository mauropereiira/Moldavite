import { render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { getBundleType } from '@tauri-apps/api/app';
import { check } from '@tauri-apps/plugin-updater';
import { __resetUpdateStoreForTests, useUpdateStore } from '@/stores/updateStore';
import { AboutSection } from './AboutSection';

const bundle = vi.hoisted(() => ({ type: 'deb' }));
vi.mock('@tauri-apps/api/app', () => ({
  getBundleType: vi.fn(async () => bundle.type),
  getVersion: async () => '2.12.0',
}));
vi.mock('@/lib/shortcuts', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/shortcuts')>()),
  CURRENT_PLATFORM: 'linux',
}));
vi.mock('@tauri-apps/plugin-updater', () => ({ check: vi.fn(async () => null) }));
vi.mock('@tauri-apps/plugin-process', () => ({ relaunch: vi.fn() }));

afterEach(() => {
  __resetUpdateStoreForTests();
  vi.clearAllMocks();
});

it.each(['deb', 'rpm'])('clears stale updates and skips AppImage checks on %s', async (type) => {
  bundle.type = type;
  const store = useUpdateStore.getState();
  useUpdateStore.setState({ availableVersion: '9.0.0', dismissed: true });
  await store.reconcileWithInstalledVersion();
  expect(useUpdateStore.getState().availableVersion).toBeNull();
  await store.checkForUpdate();
  await store.checkForUpdateSilently();
  expect(check).not.toHaveBeenCalled();
});

it.each(['deb', 'rpm'])('never downloads a previously offered update on %s', async (type) => {
  bundle.type = type;
  const download = vi.fn();
  useUpdateStore.setState({
    availableVersion: '9.0.0',
    update: { download, install: vi.fn() } as never,
  });
  await useUpdateStore.getState().installUpdate();
  expect(download).not.toHaveBeenCalled();
  expect(useUpdateStore.getState().update).toBeNull();
});

it('offers the releases link and package instructions in About', async () => {
  bundle.type = 'rpm';
  await useUpdateStore.getState().reconcileWithInstalledVersion();
  render(<AboutSection />);
  expect(await screen.findByText(/\.rpm package/i)).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'View releases on GitHub' })).toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Check for updates' })).toBeNull();
});

it('keeps AppImage checks enabled', async () => {
  bundle.type = 'appimage';
  await useUpdateStore.getState().checkForUpdate();
  expect(check).toHaveBeenCalledOnce();
});

it.each(['unavailable', 'unknown'])(
  'retries %s Linux bundle detection before installing',
  async (failure) => {
    bundle.type = 'deb';
    if (failure === 'unavailable') {
      vi.mocked(getBundleType).mockRejectedValueOnce(new Error('IPC failed'));
    } else {
      vi.mocked(getBundleType).mockResolvedValueOnce(null as never);
    }
    useUpdateStore.setState({ availableVersion: '9.0.0' });
    await useUpdateStore.getState().installUpdate();
    expect(check).not.toHaveBeenCalled();
    await useUpdateStore.getState().checkForUpdate();
    expect(useUpdateStore.getState().linuxPackage).toBe('deb');
    expect(check).not.toHaveBeenCalled();
  }
);

it('does not claim to be up to date when Linux package detection fails', async () => {
  vi.mocked(getBundleType).mockRejectedValueOnce(new Error('IPC failed'));
  await useUpdateStore.getState().checkForUpdate();
  render(<AboutSection />);
  expect(screen.queryByText(/up to date/i)).toBeNull();
  expect(await screen.findByText(/Could not identify the Linux package/)).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Check for updates' })).toBeEnabled();
});
