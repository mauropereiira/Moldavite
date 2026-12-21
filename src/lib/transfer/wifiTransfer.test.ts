import { beforeEach, expect, it, vi } from 'vitest';

const invoke = vi.hoisted(() => vi.fn());
const settle = vi.hoisted(() => ({ release: () => {} }));
vi.mock('../ipc', () => ({ safeInvoke: (...args: unknown[]) => invoke(...args) }));
vi.mock('../platform', () => ({ isMobilePlatform: () => false, isTabletPlatform: () => false }));
vi.mock('../autosaveFlush', () => ({
  settleOwedWritesFor: () =>
    new Promise<void>((resolve) => {
      settle.release = resolve;
    }),
}));

import { cancelSend, send, stopAll, stopBrowsing } from './wifiTransfer';

beforeEach(() => {
  // The device label follows the OS in the user agent; these tests run as a Mac.
  vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue(
    'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)'
  );
  invoke.mockReset().mockResolvedValue(undefined);
});

it.each([
  ['leaving the foreground', stopAll],
  ['closing the sheet', cancelSend],
  ['stopping the search', stopBrowsing],
])('a send still saving notes is dropped after %s', async (_, stop) => {
  const sending = send('abc', '123 456');
  await stop();
  settle.release();
  await expect(sending).rejects.toThrow(/stopped/);
  expect(invoke.mock.calls.map(([command]) => command)).not.toContain('wifi_send');
});

it('sends once the notes are saved', async () => {
  const sending = send('abc', '123 456', ['notes/a.md']);
  settle.release();
  await sending;
  expect(invoke).toHaveBeenCalledWith('wifi_send', {
    peer: 'abc',
    code: '123456',
    paths: ['notes/a.md'],
    device: 'Mac',
  });
});
