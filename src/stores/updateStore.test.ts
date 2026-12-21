import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { check } from '@tauri-apps/plugin-updater';
import { relaunch } from '@tauri-apps/plugin-process';
import { getVersion } from '@tauri-apps/api/app';
import {
  registerAutosaveFlush,
  registerAutosavePendingProbe,
  registerHeldSaves,
} from '@/lib/autosaveFlush';
import {
  INITIAL_UPDATE_CHECK_DELAY_MS,
  UPDATE_CHECK_INTERVAL_MS,
  __resetUpdateStoreForTests,
  isNewerVersion,
  isUpdateCheckStale,
  selectHasPendingUpdate,
  useUpdateStore,
} from './updateStore';

vi.mock('@tauri-apps/plugin-updater', () => ({
  check: vi.fn(),
}));

vi.mock('@tauri-apps/plugin-process', () => ({
  relaunch: vi.fn(),
}));

vi.mock('@tauri-apps/api/app', () => ({
  getBundleType: async () => 'appimage',
  getVersion: vi.fn(),
}));

const mockCheck = vi.mocked(check);
const mockRelaunch = vi.mocked(relaunch);
const mockGetVersion = vi.mocked(getVersion);

function mockUpdate(version = '1.8.0') {
  return {
    version,
    download: vi.fn().mockResolvedValue(undefined),
    install: vi.fn().mockResolvedValue(undefined),
  };
}

describe('updateStore', () => {
  beforeEach(() => {
    localStorage.clear();
    __resetUpdateStoreForTests();
    mockCheck.mockReset();
    mockRelaunch.mockReset().mockResolvedValue(undefined);
    mockGetVersion.mockReset().mockResolvedValue('1.0.0');
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it('treats missing and 24-hour-old successful checks as stale', () => {
    const now = Date.UTC(2026, 6, 16, 12);

    expect(isUpdateCheckStale(null, now)).toBe(true);
    expect(isUpdateCheckStale(now - UPDATE_CHECK_INTERVAL_MS + 1, now)).toBe(false);
    expect(isUpdateCheckStale(now - UPDATE_CHECK_INTERVAL_MS, now)).toBe(true);
  });

  it('drives indicator visibility from the pending version, independent of dismissal', () => {
    expect(selectHasPendingUpdate({ availableVersion: null })).toBe(false);
    expect(selectHasPendingUpdate({ availableVersion: '1.8.0' })).toBe(true);

    useUpdateStore.setState({ availableVersion: '1.8.0', dismissed: true });
    expect(selectHasPendingUpdate(useUpdateStore.getState())).toBe(true);
  });

  it('persists only app-wide update metadata under a global key', () => {
    useUpdateStore.setState({
      availableVersion: '1.8.0',
      lastCheckedAt: 1234,
      dismissed: true,
      progress: 42,
      error: 'transient',
    });

    const persisted = JSON.parse(localStorage.getItem('moldavite-updates') || '{}');
    expect(persisted.state).toEqual({
      availableVersion: '1.8.0',
      lastCheckedAt: 1234,
      dismissed: true,
      autoCheck: true,
    });
  });

  it('records a successful automatic discovery without requesting a notification', async () => {
    const update = mockUpdate();
    mockCheck.mockResolvedValue(update as never);

    await useUpdateStore.getState().checkForUpdateSilently();

    const state = useUpdateStore.getState();
    expect(state.availableVersion).toBe('1.8.0');
    expect(state.update).toBe(update);
    expect(state.dismissed).toBe(true);
    expect(state.error).toBeNull();
    expect(state.lastCheckedAt).toEqual(expect.any(Number));
  });

  it('clears a pending indicator when a successful check offers no update', async () => {
    useUpdateStore.setState({ availableVersion: '1.8.0', dismissed: true });
    mockCheck.mockResolvedValue(null);

    await useUpdateStore.getState().checkForUpdateSilently();

    expect(useUpdateStore.getState().availableVersion).toBeNull();
    expect(selectHasPendingUpdate(useUpdateStore.getState())).toBe(false);
  });

  it('logs automatic failures without surfacing an error or advancing lastCheckedAt', async () => {
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    mockCheck.mockRejectedValue(new Error('404 latest.json'));

    await useUpdateStore.getState().checkForUpdateSilently();

    expect(consoleError).toHaveBeenCalledWith(
      '[updateStore] Automatic update check failed:',
      expect.any(Error)
    );
    expect(useUpdateStore.getState().error).toBeNull();
    expect(useUpdateStore.getState().lastCheckedAt).toBeNull();
  });

  it('surfaces manual failures without advancing lastCheckedAt', async () => {
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    mockCheck.mockRejectedValue(new Error('Could not reach update server'));

    await useUpdateStore.getState().checkForUpdate();

    expect(consoleError).toHaveBeenCalled();
    expect(useUpdateStore.getState().error).toBe('Could not reach update server');
    expect(useUpdateStore.getState().lastCheckedAt).toBeNull();
  });

  it('keeps the explicit notification path for a successful manual check', async () => {
    mockCheck.mockResolvedValue(mockUpdate() as never);

    await useUpdateStore.getState().checkForUpdate();

    expect(useUpdateStore.getState().availableVersion).toBe('1.8.0');
    expect(useUpdateStore.getState().dismissed).toBe(false);
  });

  it('clears the pending indicator after installation completes', async () => {
    const update = mockUpdate();
    useUpdateStore.setState({ availableVersion: update.version, update: update as never });

    await useUpdateStore.getState().installUpdate();

    expect(update.install).toHaveBeenCalled();
    expect(useUpdateStore.getState().availableVersion).toBeNull();
    expect(mockRelaunch).toHaveBeenCalled();
  });

  it('does not relaunch after an update when the pending autosave flush fails', async () => {
    const update = mockUpdate();
    const flush = vi.fn().mockRejectedValue(new Error('disk full'));
    const unregisterFlush = registerAutosaveFlush(flush);
    const unregisterProbe = registerAutosavePendingProbe(() => 'notes/unsaved.md');
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    useUpdateStore.setState({ availableVersion: update.version, update: update as never });

    await useUpdateStore.getState().installUpdate();

    unregisterProbe();
    unregisterFlush();
    consoleError.mockRestore();
    expect(flush).toHaveBeenCalledTimes(1);
    expect(update.install).not.toHaveBeenCalled();
    expect(mockRelaunch).not.toHaveBeenCalled();
    expect(useUpdateStore.getState().availableVersion).toBe(update.version);
    expect(useUpdateStore.getState().error).not.toBeNull();
  });

  it('does not relaunch while a save held after a failed leave still fails', async () => {
    const update = mockUpdate();
    const saveNow = vi.fn().mockResolvedValue(undefined);
    const unregisterHeld = registerHeldSaves({ saveNow, isPending: () => true });
    useUpdateStore.setState({ availableVersion: update.version, update: update as never });

    await useUpdateStore.getState().installUpdate();

    unregisterHeld();
    expect(saveNow).toHaveBeenCalledTimes(1);
    expect(mockRelaunch).not.toHaveBeenCalled();
    expect(useUpdateStore.getState().error).toContain('could not be saved');
  });

  it('relaunches once the held save goes through', async () => {
    const update = mockUpdate();
    let held = true;
    const unregisterHeld = registerHeldSaves({
      saveNow: async () => {
        held = false;
      },
      isPending: () => held,
    });
    useUpdateStore.setState({ availableVersion: update.version, update: update as never });

    await useUpdateStore.getState().installUpdate();

    unregisterHeld();
    expect(mockRelaunch).toHaveBeenCalled();
  });

  it('reacquires an updater handle before installing persisted pending metadata', async () => {
    const update = mockUpdate();
    useUpdateStore.setState({ availableVersion: update.version, update: null });
    mockCheck.mockResolvedValue(update as never);

    await useUpdateStore.getState().installUpdate();

    expect(mockCheck).toHaveBeenCalledTimes(1);
    expect(update.install).toHaveBeenCalled();
    expect(useUpdateStore.getState().availableVersion).toBeNull();
  });

  it('downloads, settles pending writes, then installs with progress', async () => {
    const update = mockUpdate();
    const order: string[] = [];
    update.download.mockImplementation(async (onEvent) => {
      order.push('download');
      onEvent({ event: 'Started', data: { contentLength: 100 } });
      onEvent({ event: 'Progress', data: { chunkLength: 40 } });
      expect(useUpdateStore.getState().progress).toBe(40);
      onEvent({ event: 'Finished' });
    });
    update.install.mockImplementation(async () => {
      order.push('install');
    });
    const unregister = registerAutosaveFlush(async () => {
      order.push('save');
    });
    useUpdateStore.setState({ availableVersion: update.version, update: update as never });
    try {
      await useUpdateStore.getState().installUpdate();
      expect(order).toEqual(['download', 'save', 'install', 'save']);
      expect(useUpdateStore.getState().progress).toBe(100);
    } finally {
      unregister();
    }
  });

  it('compares versions numerically', () => {
    expect(isNewerVersion('2.5.1', '2.5.0')).toBe(true);
    expect(isNewerVersion('2.10.0', '2.9.9')).toBe(true);
    expect(isNewerVersion('2.5.0', '2.5.0')).toBe(false);
    expect(isNewerVersion('2.4.9', '2.5.0')).toBe(false);
  });

  it('drops a persisted pending version that the running app already has', async () => {
    mockGetVersion.mockResolvedValue('2.5.0');
    useUpdateStore.setState({ availableVersion: '2.5.0', update: null });

    await useUpdateStore.getState().reconcileWithInstalledVersion();

    expect(useUpdateStore.getState().availableVersion).toBeNull();
  });

  it('keeps a persisted pending version newer than the running app', async () => {
    mockGetVersion.mockResolvedValue('2.5.0');
    useUpdateStore.setState({ availableVersion: '2.5.1', update: null });

    await useUpdateStore.getState().reconcileWithInstalledVersion();

    expect(useUpdateStore.getState().availableVersion).toBe('2.5.1');
  });

  it('refuses to reinstall a pending version the running app already has', async () => {
    // Windows: the updater exits the process inside downloadAndInstall, so the
    // post-install clear never ran and the new app rehydrated the old pending
    // version (#125). Update must not re-check, download, or relaunch.
    mockGetVersion.mockResolvedValue('2.5.0');
    useUpdateStore.setState({ availableVersion: '2.5.0', update: null });

    await useUpdateStore.getState().installUpdate();

    expect(mockCheck).not.toHaveBeenCalled();
    expect(mockRelaunch).not.toHaveBeenCalled();
    expect(useUpdateStore.getState().availableVersion).toBeNull();
    expect(useUpdateStore.getState().downloading).toBe(false);
  });

  it('reconciles the pending version as soon as periodic checks start', async () => {
    mockGetVersion.mockResolvedValue('2.5.0');
    useUpdateStore.setState({ availableVersion: '2.5.0', update: null });

    const stop = useUpdateStore.getState().startPeriodicChecks();
    await vi.waitFor(() => expect(useUpdateStore.getState().availableVersion).toBeNull());
    stop();
  });

  it('checks after 15 seconds and every 24 hours while running', async () => {
    vi.useFakeTimers();
    mockCheck.mockResolvedValue(null);
    const cleanup = useUpdateStore.getState().startPeriodicChecks();

    await vi.advanceTimersByTimeAsync(INITIAL_UPDATE_CHECK_DELAY_MS - 1);
    expect(mockCheck).not.toHaveBeenCalled();

    await vi.advanceTimersByTimeAsync(1);
    expect(mockCheck).toHaveBeenCalledTimes(1);

    await vi.advanceTimersByTimeAsync(UPDATE_CHECK_INTERVAL_MS - INITIAL_UPDATE_CHECK_DELAY_MS);
    expect(mockCheck).toHaveBeenCalledTimes(2);

    cleanup();
  });

  it('checks on focus only when the last successful check is stale', async () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date('2026-07-16T12:00:00Z'));
    mockCheck.mockResolvedValue(null);
    const now = Date.now();
    const cleanup = useUpdateStore.getState().startPeriodicChecks();

    useUpdateStore.setState({ lastCheckedAt: now - UPDATE_CHECK_INTERVAL_MS + 1 });
    window.dispatchEvent(new Event('focus'));
    await Promise.resolve();
    expect(mockCheck).not.toHaveBeenCalled();

    useUpdateStore.setState({ lastCheckedAt: now - UPDATE_CHECK_INTERVAL_MS });
    window.dispatchEvent(new Event('focus'));
    await Promise.resolve();
    expect(mockCheck).toHaveBeenCalledTimes(1);

    cleanup();
  });

  it('runs no automatic checks — launch, interval, or focus — while autoCheck is off', async () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date('2026-07-16T12:00:00Z'));
    mockCheck.mockResolvedValue(null);
    useUpdateStore.setState({ autoCheck: false, lastCheckedAt: null });
    const cleanup = useUpdateStore.getState().startPeriodicChecks();

    await vi.advanceTimersByTimeAsync(UPDATE_CHECK_INTERVAL_MS);
    window.dispatchEvent(new Event('focus'));
    await Promise.resolve();

    expect(mockCheck).not.toHaveBeenCalled();

    cleanup();
  });

  it('lets a manual check run while autoCheck is off', async () => {
    useUpdateStore.setState({ autoCheck: false });
    mockCheck.mockResolvedValue(mockUpdate() as never);

    await useUpdateStore.getState().checkForUpdate();

    expect(mockCheck).toHaveBeenCalledTimes(1);
    expect(useUpdateStore.getState().availableVersion).toBe('1.8.0');
  });
});
