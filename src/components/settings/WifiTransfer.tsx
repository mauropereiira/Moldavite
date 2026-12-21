import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { DialogSurface } from '@/components/ui/DialogSurface';
import { CloseButton } from '@/components/ui/CloseButton';
import { summary } from '@/lib/transfer/forgeTransfer';
import {
  cancelSend,
  decide,
  formatCode,
  formatSize,
  isSettled,
  send,
  startBrowsing,
  startReceiving,
  stopBrowsing,
  stopReceiving,
  useWifiStatus,
  type Offer,
} from '@/lib/transfer/wifiTransfer';

const message = (error: unknown) => String(error).replace(/^Error: /, '');

function Sheet({
  title,
  onClose,
  children,
}: {
  title: string;
  onClose: () => void;
  children: ReactNode;
}) {
  return createPortal(
    <div className="fixed inset-0 modal-backdrop-dark flex items-center justify-center z-[var(--z-dialog)] modal-backdrop-enter">
      <DialogSurface
        onEscape={onClose}
        aria-labelledby="wifi-transfer-title"
        className="p-5 max-w-sm w-full mx-4 max-h-[85dvh] overflow-auto modal-elevated modal-content-enter space-y-3 text-sm break-words"
        style={{ borderRadius: 'var(--radius-md)', color: 'var(--text-primary)' }}
      >
        <div className="dialog-head">
          <h3 id="wifi-transfer-title" className="text-lg font-semibold">
            {title}
          </h3>
          <CloseButton
            onClick={onClose}
            label="Close"
            className="mobile:min-w-11 mobile:min-h-11"
          />
        </div>
        {children}
      </DialogSurface>
    </div>,
    document.body
  );
}

function Progress({ done, total, label }: { done: number; total: number; label: string }) {
  return (
    <div className="space-y-1">
      <progress className="w-full" max={total || 1} value={done} aria-label={label} />
      <p style={{ color: 'var(--text-secondary)' }}>
        {formatSize(done)} of {formatSize(total)}
      </p>
    </div>
  );
}

function Failed({ text }: { text: string }) {
  return (
    <p role="alert" className="settings-error">
      {text}
    </p>
  );
}

/**
 * Shows the one-time code and listens only while open; closing it, or the
 * app leaving the foreground, stops listening. A received archive is handed
 * to `onReceived`, which opens the normal import preview.
 */
export function WifiReceiveSheet({
  onClose,
  onReceived,
}: {
  onClose: () => void;
  onReceived: (offer: Offer) => void;
}) {
  const [status, update] = useWifiStatus();
  const [session, setSession] = useState<string | null>(null);
  const [startError, setStartError] = useState('');
  const handedOver = useRef(false);
  const latestStart = useRef(0);
  const view = status.receive && status.receive.session === session ? status.receive : null;

  /** Only the newest start names the session; an older one finishing late is ignored. */
  const listen = useCallback(() => {
    const start = ++latestStart.current;
    return startReceiving()
      .then((started) => {
        update(started);
        if (start === latestStart.current) setSession(started.receive?.session ?? null);
      })
      .catch((error) => {
        if (start === latestStart.current) setStartError(message(error));
      });
  }, [update]);
  const start = () => {
    setStartError('');
    void listen();
  };

  useEffect(() => {
    void listen();
    return () => {
      void stopReceiving();
    };
  }, [listen]);

  useEffect(() => {
    if (view?.phase === 'done' && status.received && !handedOver.current) {
      handedOver.current = true;
      onReceived(status.received);
    }
  }, [view?.phase, status.received, onReceived]);

  const offer = view?.offer;
  const offerId = view?.phase === 'offer' ? view.offerId : null;
  const code = view?.phase === 'listening' ? view.code : null;
  return (
    <Sheet title="Receive over Wi-Fi" onClose={onClose}>
      {startError && <Failed text={startError} />}
      {view && code && (
        <>
          <p>
            On the other device, open Send over Wi-Fi, choose <strong>{view.label}</strong> and
            enter this code:
          </p>
          <p
            className="text-3xl font-semibold tracking-widest text-center tabular-nums"
            aria-label={`Code ${code.split('').join(' ')}`}
          >
            {formatCode(code)}
          </p>
          {view.attemptsLeft < 3 && (
            <p role="status">
              Wrong code entered. {view.attemptsLeft} {view.attemptsLeft === 1 ? 'try' : 'tries'}{' '}
              left before a new code is needed.
            </p>
          )}
          <p style={{ color: 'var(--text-secondary)' }}>
            Keep this open. Moldavite stops listening when you close it or leave the app.
          </p>
        </>
      )}
      {offer && offerId && (
        <>
          <p role="alert">
            <strong>{offer.sender}</strong> wants to send{' '}
            {offer.selection ? 'selected notes' : `the Forge “${offer.name}”`}.
          </p>
          <p>
            {summary(offer.counts)} · {formatSize(offer.size)}
          </p>
          <p style={{ color: 'var(--text-secondary)' }}>
            Nothing is saved until you accept. You choose where it goes next.
          </p>
          <div className="flex justify-end gap-3">
            <button className="btn min-h-11" onClick={() => void decide(offerId, false)}>
              Decline
            </button>
            <button className="btn btn-primary min-h-11" onClick={() => void decide(offerId, true)}>
              Accept
            </button>
          </div>
        </>
      )}
      {view?.phase === 'transferring' && offer && (
        <>
          <p role="status">Receiving from {offer.sender}…</p>
          <Progress done={view.done} total={offer.size} label="Received" />
          <div className="flex justify-end">
            <button className="btn min-h-11" onClick={() => void stopReceiving()}>
              Cancel
            </button>
          </div>
        </>
      )}
      {view?.phase === 'done' && <p role="status">Received. Opening the preview…</p>}
      {view && (view.phase === 'failed' || view.phase === 'cancelled') && (
        <>
          {view.error && view.error.kind !== 'cancelled' ? (
            <Failed text={view.error.message} />
          ) : (
            <p role="status">Receiving stopped.</p>
          )}
          <div className="flex justify-end gap-3">
            <button className="btn min-h-11" onClick={onClose}>
              Close
            </button>
            <button className="btn btn-primary min-h-11" onClick={start}>
              Start again
            </button>
          </div>
        </>
      )}
      {!view && !startError && <p role="status">Starting…</p>}
    </Sheet>
  );
}

/** Sends the whole Forge, or `paths` (Forge-relative note paths) when given. */
export function WifiSendSheet({ paths, onClose }: { paths?: string[]; onClose: () => void }) {
  const [status, update] = useWifiStatus();
  const [peer, setPeer] = useState<string | null>(null);
  const [code, setCode] = useState('');
  const [error, setError] = useState('');
  const [submitted, setSubmitted] = useState(false);
  const codeInput = useRef<HTMLInputElement>(null);
  const view = submitted ? status.send : null;
  const active = view !== null && !isSettled(view.phase);
  const peers = status.peers;
  const chosen = peers.find((p) => p.id === peer) ?? (peers.length === 1 ? peers[0] : undefined);

  const look = useCallback(
    () =>
      startBrowsing()
        .then(update)
        .catch((e) => setError(message(e))),
    [update]
  );
  const browse = () => {
    setError('');
    void look();
  };

  useEffect(() => {
    void look();
    return () => {
      void cancelSend();
      void stopBrowsing();
    };
  }, [look]);

  useEffect(() => {
    if (view?.phase === 'failed' && view.error?.kind === 'wrongCode') {
      codeInput.current?.focus();
      codeInput.current?.select();
    }
  }, [view?.phase, view?.error?.kind]);

  const submit = async () => {
    if (!chosen) return;
    setError('');
    try {
      update(await send(chosen.id, code, paths));
      setSubmitted(true);
    } catch (e) {
      setError(message(e));
    }
  };

  const what = paths ? `${paths.length} ${paths.length === 1 ? 'note' : 'notes'}` : 'this Forge';
  const close = active ? () => void cancelSend() : onClose;

  return (
    <Sheet title={`Send ${what} over Wi-Fi`} onClose={close}>
      {!active && view?.phase !== 'done' && (
        <form
          className="space-y-3"
          onSubmit={(event) => {
            event.preventDefault();
            void submit();
          }}
        >
          <fieldset>
            <legend className="font-medium">Receiving device</legend>
            {peers.length === 0 ? (
              <p role="status" style={{ color: 'var(--text-secondary)' }}>
                {status.browsing
                  ? 'Looking for devices… On the other device, open Settings → Data → Receive over Wi-Fi.'
                  : 'Not looking for devices.'}
              </p>
            ) : (
              peers.map((p) => (
                <label key={p.id} className="flex items-center gap-2 min-h-11 cursor-pointer">
                  <input
                    type="radio"
                    name="wifi-peer"
                    checked={chosen?.id === p.id}
                    onChange={() => setPeer(p.id)}
                  />
                  {p.label}
                </label>
              ))
            )}
            {!status.browsing && (
              <button type="button" className="btn min-h-11" onClick={browse}>
                Look again
              </button>
            )}
          </fieldset>
          <label className="block">
            <span className="block mb-1">
              Code shown on {chosen ? chosen.label : 'the other device'}
            </span>
            <input
              ref={codeInput}
              className="settings-input w-full min-h-11 text-lg tracking-widest tabular-nums"
              inputMode="numeric"
              autoComplete="one-time-code"
              maxLength={7}
              value={code}
              onChange={(event) => setCode(event.target.value.replace(/[^0-9 ]/g, ''))}
            />
          </label>
          {status.browseError && <Failed text={status.browseError} />}
          {view?.error && view.error.kind !== 'cancelled' && <Failed text={view.error.message} />}
          {error && <Failed text={error} />}
          <div className="flex justify-end gap-3">
            <button type="button" className="btn min-h-11" onClick={onClose}>
              Cancel
            </button>
            <button
              type="submit"
              className="btn btn-primary min-h-11"
              disabled={!chosen || code.replace(/\s/g, '').length !== 6}
            >
              Send
            </button>
          </div>
        </form>
      )}
      {active && view && (
        <>
          <p role="status">
            {view.phase === 'preparing' && 'Preparing…'}
            {view.phase === 'connecting' && `Connecting to ${view.peer}…`}
            {view.phase === 'waiting' && `Waiting for ${view.peer} to accept…`}
            {view.phase === 'transferring' && `Sending to ${view.peer}…`}
          </p>
          {view.phase === 'transferring' && (
            <Progress done={view.done} total={view.total} label="Sent" />
          )}
          <div className="flex justify-end">
            <button className="btn min-h-11" onClick={() => void cancelSend()}>
              Cancel
            </button>
          </div>
        </>
      )}
      {view?.phase === 'done' && (
        <>
          <p role="status">Sent to {view.peer}. Choose where to put it on that device.</p>
          <div className="flex justify-end">
            <button className="btn btn-primary min-h-11" onClick={onClose}>
              Done
            </button>
          </div>
        </>
      )}
    </Sheet>
  );
}
