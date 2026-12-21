import { useEffect, useState } from 'react';
import { Channel } from '@tauri-apps/api/core';
import { safeInvoke } from '../ipc';
import { isMobilePlatform, isTabletPlatform } from '../platform';
import { settleOwedWritesFor } from '../autosaveFlush';
import type { Counts } from './forgeTransfer';

export type Phase =
  | 'preparing'
  | 'listening'
  | 'connecting'
  | 'offer'
  | 'waiting'
  | 'transferring'
  | 'done'
  | 'failed'
  | 'cancelled';

export interface Failure {
  kind:
    | 'wrongCode'
    | 'tooManyAttempts'
    | 'gone'
    | 'declined'
    | 'tooLarge'
    | 'permission'
    | 'timeout'
    | 'network'
    | 'invalid'
    | 'stale'
    | 'disk'
    | 'cancelled';
  message: string;
}

export interface Offer {
  sender: string;
  name: string;
  selection: boolean;
  counts: Counts;
  size: number;
}

export interface ReceiveView {
  /** Names this receive session; the sheet follows it, not the code. */
  session: string;
  phase: Phase;
  /** Cleared once a sender pairs or the session ends. */
  code: string | null;
  label: string;
  attemptsLeft: number;
  offer: Offer | null;
  /** Names the offer on screen; the answer must quote it. */
  offerId: string | null;
  done: number;
  error: Failure | null;
}

export interface SendView {
  phase: Phase;
  peer: string;
  done: number;
  total: number;
  error: Failure | null;
}

export interface WifiStatus {
  /** Grows with every change; older updates are ignored. */
  revision: number;
  receive: ReceiveView | null;
  send: SendView | null;
  browsing: boolean;
  peers: { id: string; label: string }[];
  browseError: string | null;
  received: Offer | null;
}

export const EMPTY_STATUS: WifiStatus = {
  revision: 0,
  receive: null,
  send: null,
  browsing: false,
  peers: [],
  browseError: null,
  received: null,
};

export function deviceKind(): string {
  if (isTabletPlatform()) return 'iPad';
  if (isMobilePlatform()) return 'iPhone';
  const platform = typeof navigator === 'undefined' ? '' : navigator.userAgent;
  if (/Windows/i.test(platform)) return 'Windows PC';
  if (/Linux|X11/i.test(platform)) return 'Linux PC';
  return 'Mac';
}

export const startReceiving = () =>
  safeInvoke<WifiStatus>('wifi_receive_start', { device: deviceKind() });
export const stopReceiving = () => safeInvoke<void>('wifi_receive_stop');
export const decide = (offer: string, accept: boolean) =>
  safeInvoke<void>('wifi_receive_decide', { offer, accept });
export const startBrowsing = () => safeInvoke<WifiStatus>('wifi_browse_start');
export const discardReceived = () => safeInvoke<void>('wifi_discard_received');

/** Bumped by anything that ends sending, so a send still waiting for notes
 * to save never starts after the sheet closed or the app left the foreground. */
let sendEpoch = 0;

export const stopBrowsing = () => {
  sendEpoch += 1;
  return safeInvoke<void>('wifi_browse_stop');
};
export const cancelSend = () => {
  sendEpoch += 1;
  return safeInvoke<void>('wifi_send_cancel');
};
export const stopAll = () => {
  sendEpoch += 1;
  return safeInvoke<void>('wifi_stop_all');
};

export async function send(peer: string, code: string, paths?: string[]) {
  const epoch = sendEpoch;
  await settleOwedWritesFor('Send');
  if (epoch !== sendEpoch) throw new Error('Sending stopped. Try again.');
  return safeInvoke<WifiStatus>('wifi_send', {
    peer,
    code: code.replace(/\s/g, ''),
    paths: paths ?? null,
    device: deviceKind(),
  });
}

/** "123456" as "123 456", the way the code is read aloud and typed. */
export function formatCode(code: string) {
  return code.length === 6 ? `${code.slice(0, 3)} ${code.slice(3)}` : code;
}

export function formatSize(bytes: number) {
  if (bytes < 1024) return `${bytes} bytes`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
  return `${(bytes / 1024 / 1024 / 1024).toFixed(2)} GB`;
}

export function isSettled(phase: Phase | undefined) {
  return phase === 'done' || phase === 'failed' || phase === 'cancelled';
}

/**
 * One status channel per page. The backend keeps every channel it is given,
 * so sheets share this one instead of opening their own on each mount.
 */
let latest = EMPTY_STATUS;
let updates: Channel<WifiStatus> | null = null;
const watchers = new Set<(status: WifiStatus) => void>();

/** Takes `next` unless something newer already arrived. */
function update(next: WifiStatus | null | undefined) {
  if (!next || next.revision < latest.revision) return;
  latest = next;
  for (const watcher of watchers) watcher(next);
}

/**
 * Live transfer status. Leaving the foreground stops listening, browsing and
 * sending: a receiver must never stay reachable from a backgrounded app.
 */
export function useWifiStatus() {
  const [status, setStatus] = useState<WifiStatus>(latest);
  useEffect(() => {
    watchers.add(setStatus);
    updates ??= new Channel<WifiStatus>(update);
    void safeInvoke<WifiStatus>('wifi_watch', { updates }).then(update);
    const onVisibility = () => {
      if (document.visibilityState === 'hidden') void stopAll();
    };
    document.addEventListener('visibilitychange', onVisibility);
    return () => {
      watchers.delete(setStatus);
      if (watchers.size === 0) latest = EMPTY_STATUS;
      document.removeEventListener('visibilitychange', onVisibility);
    };
  }, []);
  return [status, update] as const;
}
