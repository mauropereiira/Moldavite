import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { StrictMode } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { registerHeldSaves } from '@/lib/autosaveFlush';
import { EMPTY_STATUS, type ReceiveView, type WifiStatus } from '@/lib/transfer/wifiTransfer';
import { WifiReceiveSheet, WifiSendSheet } from './WifiTransfer';
import { SettingsData } from './SettingsData';

const invoke = vi.hoisted(() => vi.fn());
const emit = vi.hoisted(() => ({
  current: null as null | ((event: { payload: unknown }) => void),
}));
vi.mock('@/lib/ipc', () => ({ safeInvoke: (...args: unknown[]) => invoke(...args) }));
vi.mock('@tauri-apps/api/core', () => ({
  Channel: class {
    constructor(onmessage: (status: unknown) => void) {
      emit.current = (event) => onmessage(event.payload);
    }
  },
}));
vi.mock('@/lib/platform', () => ({ isMobilePlatform: () => false, isTabletPlatform: () => false }));

const counts = {
  dailyNotes: 1,
  weeklyNotes: 0,
  standaloneNotes: 2,
  images: 1,
  templates: 0,
  skipped: 0,
  bytes: 900,
};
const offer = { sender: 'iPhone 7F3K', name: 'Work', selection: false, counts, size: 2048 };
const base: ReceiveView = {
  session: 's1',
  phase: 'listening',
  code: '123456',
  label: 'Mac Q2W3',
  attemptsLeft: 3,
  offer: null,
  offerId: null,
  done: 0,
  error: null,
};
const listening: WifiStatus = { ...EMPTY_STATUS, receive: base };

function push(status: WifiStatus) {
  act(() => emit.current?.({ payload: status }));
}

let unregister: () => void;
beforeEach(() => {
  // The device label follows the OS in the user agent; these tests run as a Mac.
  vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue(
    'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)'
  );
  invoke.mockReset().mockImplementation(async (command: string) => {
    if (command === 'wifi_receive_start') return listening;
    if (command === 'wifi_watch') return EMPTY_STATUS;
    if (command === 'wifi_browse_start') return { ...EMPTY_STATUS, browsing: true };
    if (command === 'wifi_send') return EMPTY_STATUS;
    return undefined;
  });
  unregister = registerHeldSaves({ saveNow: async () => {}, isPending: () => false });
});
afterEach(() => unregister());

it('shows the code, asks before accepting and stops listening when closed', async () => {
  const onReceived = vi.fn();
  const view = render(<WifiReceiveSheet onClose={() => {}} onReceived={onReceived} />);
  await waitFor(() => expect(emit.current).not.toBeNull());
  expect(invoke).toHaveBeenCalledWith('wifi_receive_start', { device: 'Mac' });
  push(listening);
  expect(await screen.findByLabelText('Code 1 2 3 4 5 6')).toHaveTextContent('123 456');
  expect(screen.getByText('Mac Q2W3')).toBeInTheDocument();

  const paired = { ...base, code: null };
  push({ ...listening, receive: { ...paired, phase: 'offer', offer, offerId: 'o1' } });
  expect(screen.getByRole('alert')).toHaveTextContent('iPhone 7F3K wants to send the Forge “Work”');
  expect(screen.getByText(/Nothing is saved until you accept/)).toBeInTheDocument();
  fireEvent.click(screen.getByRole('button', { name: 'Accept' }));
  expect(invoke).toHaveBeenCalledWith('wifi_receive_decide', { offer: 'o1', accept: true });

  push({
    ...listening,
    receive: { ...paired, phase: 'transferring', offer, done: 1024 },
  });
  expect(screen.getByRole('progressbar', { name: 'Received' })).toBeInTheDocument();

  push({ ...listening, receive: { ...paired, phase: 'done' }, received: offer });
  expect(onReceived).toHaveBeenCalledWith(offer);

  view.unmount();
  expect(invoke).toHaveBeenCalledWith('wifi_receive_stop');
});

it('keeps the newest status when an older snapshot or event arrives late', async () => {
  let snapshot!: (status: WifiStatus) => void;
  invoke.mockImplementation(async (command: string) => {
    if (command === 'wifi_watch') return new Promise((resolve) => (snapshot = resolve));
    if (command === 'wifi_receive_start') return { ...listening, revision: 2 };
    return undefined;
  });
  render(<WifiReceiveSheet onClose={() => {}} onReceived={() => {}} />);
  expect(await screen.findByLabelText('Code 1 2 3 4 5 6')).toBeInTheDocument();
  await act(async () => snapshot({ ...EMPTY_STATUS, revision: 0 }));
  push({ ...EMPTY_STATUS, revision: 1 });
  expect(screen.getByLabelText('Code 1 2 3 4 5 6')).toBeInTheDocument();
});

it('opens one status channel for the page however often the sheets mount', async () => {
  const first = render(<WifiReceiveSheet onClose={() => {}} onReceived={() => {}} />);
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('wifi_watch', expect.anything()));
  first.unmount();
  render(<WifiSendSheet onClose={() => {}} />);
  await waitFor(() =>
    expect(invoke.mock.calls.filter(([command]) => command === 'wifi_watch')).toHaveLength(2)
  );
  const channels = invoke.mock.calls
    .filter(([command]) => command === 'wifi_watch')
    .map(([, args]) => (args as { updates: unknown }).updates);
  expect(channels[0]).toBe(channels[1]);
});

it('ignores a start that returns after a newer one', async () => {
  let late!: (status: WifiStatus) => void;
  let starts = 0;
  invoke.mockImplementation(async (command: string) => {
    if (command === 'wifi_receive_start') {
      starts += 1;
      if (starts === 1) return new Promise((resolve) => (late = resolve));
      return { ...listening, revision: 3, receive: { ...base, session: 's2' } };
    }
    if (command === 'wifi_watch') return EMPTY_STATUS;
    return undefined;
  });
  render(
    <StrictMode>
      <WifiReceiveSheet onClose={() => {}} onReceived={() => {}} />
    </StrictMode>
  );
  expect(await screen.findByLabelText('Code 1 2 3 4 5 6')).toBeInTheDocument();
  await act(async () =>
    late({ ...listening, revision: 1, receive: { ...base, session: 's1', phase: 'cancelled' } })
  );
  expect(screen.getByLabelText('Code 1 2 3 4 5 6')).toBeInTheDocument();
});

it('ignores a finished session left from an earlier sheet', async () => {
  const onReceived = vi.fn();
  render(<WifiReceiveSheet onClose={() => {}} onReceived={onReceived} />);
  await waitFor(() => expect(emit.current).not.toBeNull());
  push({
    ...listening,
    receive: { ...base, session: 's0', code: null, phase: 'done' },
    received: offer,
  });
  await screen.findByText('Starting…');
  expect(onReceived).not.toHaveBeenCalled();
});

it('stops everything when the app leaves the foreground', async () => {
  render(<WifiReceiveSheet onClose={() => {}} onReceived={() => {}} />);
  await waitFor(() => expect(emit.current).not.toBeNull());
  Object.defineProperty(document, 'visibilityState', { value: 'hidden', configurable: true });
  document.dispatchEvent(new Event('visibilitychange'));
  expect(invoke).toHaveBeenCalledWith('wifi_stop_all');
  Object.defineProperty(document, 'visibilityState', { value: 'visible', configurable: true });
});

it('reports a denied local network permission', async () => {
  render(<WifiReceiveSheet onClose={() => {}} onReceived={() => {}} />);
  await waitFor(() => expect(emit.current).not.toBeNull());
  push({
    ...listening,
    receive: {
      ...base,
      phase: 'failed',
      error: { kind: 'permission', message: 'Moldavite can’t use the local network.' },
    },
  });
  expect(screen.getByRole('alert')).toHaveTextContent('can’t use the local network');
  expect(screen.getByRole('button', { name: 'Start again' })).toBeInTheDocument();
});

it('sends to the chosen device with the typed code and retries a wrong one', async () => {
  const view = render(<WifiSendSheet paths={['notes/a.md']} onClose={() => {}} />);
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('wifi_browse_start'));
  push({ ...EMPTY_STATUS, browsing: true, peers: [{ id: 'abc', label: 'Mac Q2W3' }] });
  expect(screen.getByRole('heading')).toHaveTextContent('Send 1 note over Wi-Fi');
  const input = screen.getByLabelText('Code shown on Mac Q2W3');
  const sendButton = screen.getByRole('button', { name: 'Send' });
  fireEvent.change(input, { target: { value: '123 45' } });
  expect(sendButton).toBeDisabled();
  fireEvent.change(input, { target: { value: '123 456x' } });
  expect(input).toHaveValue('123 456');
  fireEvent.click(sendButton);
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith('wifi_send', {
      peer: 'abc',
      code: '123456',
      paths: ['notes/a.md'],
      device: 'Mac',
    })
  );

  push({
    ...EMPTY_STATUS,
    browsing: true,
    peers: [{ id: 'abc', label: 'Mac Q2W3' }],
    send: { phase: 'waiting', peer: 'Mac Q2W3', done: 0, total: 10, error: null },
  });
  expect(screen.getByRole('status')).toHaveTextContent('Waiting for Mac Q2W3 to accept');
  push({
    ...EMPTY_STATUS,
    browsing: true,
    peers: [{ id: 'abc', label: 'Mac Q2W3' }],
    send: {
      phase: 'failed',
      peer: 'Mac Q2W3',
      done: 0,
      total: 10,
      error: { kind: 'wrongCode', message: 'Wrong code. 2 tries left.' },
    },
  });
  expect(screen.getByRole('alert')).toHaveTextContent('Wrong code. 2 tries left.');
  expect(screen.getByLabelText('Code shown on Mac Q2W3')).toHaveFocus();

  view.unmount();
  expect(invoke).toHaveBeenCalledWith('wifi_send_cancel');
  expect(invoke).toHaveBeenCalledWith('wifi_browse_stop');
});

async function receivePreview(extra: Record<string, unknown> = {}) {
  invoke.mockImplementation(async (command: string) => {
    if (command === 'wifi_receive_start') return listening;
    if (command === 'wifi_import_received')
      return {
        counts,
        newName: 'Work',
        currentName: 'Notes',
        conflicts: 0,
        currentNotes: 3,
        currentImages: 0,
        selection: false,
        canReplace: true,
        legacy: false,
        otherFiles: 0,
        fingerprint: 'f',
        ...extra,
      };
    return EMPTY_STATUS;
  });
  render(<SettingsData />);
  fireEvent.click(screen.getByRole('button', { name: 'Receive over Wi-Fi…' }));
  await waitFor(() => expect(emit.current).not.toBeNull());
  push({ ...listening, receive: { ...base, phase: 'done', offer }, received: offer });
  expect(await screen.findByText('New Forge “Work”')).toBeInTheDocument();
}

it('names files in a received Forge that are not notes', async () => {
  await receivePreview({ otherFiles: 2 });
  expect(screen.getByText('Includes 2 files that aren’t notes.')).toBeInTheDocument();
});

it('claims Markdown only for a selection that holds nothing else', async () => {
  await receivePreview({ selection: true, otherFiles: 1 });
  expect(screen.queryByText(/Markdown only/)).not.toBeInTheDocument();
  expect(screen.getByText('Includes 1 file that isn’t a note.')).toBeInTheDocument();
});

it('opens the normal import preview for what was received and discards it on cancel', async () => {
  await receivePreview();
  expect(invoke).toHaveBeenCalledWith('wifi_import_received', {
    transfer: { mode: 'preview', expected: undefined },
  });
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(invoke).toHaveBeenCalledWith('wifi_discard_received');
});
