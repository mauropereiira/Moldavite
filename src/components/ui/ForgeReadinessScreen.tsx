import { useState, type CSSProperties } from 'react';
import { useForgeStore } from '@/stores/forgeStore';
import { useForgeReadinessStore } from '@/lib/forgeReadiness';
import { DotLoader } from './DotLoader';

// Rendered straight into #root, which has no height of its own: `h-full`
// collapsed to the content and left it at the top, under the status bar.
const SCREEN: CSSProperties = {
  boxSizing: 'border-box',
  height: '100vh',
  padding: 'max(24px, env(safe-area-inset-top)) 24px max(24px, env(safe-area-inset-bottom))',
};

/** Stands in for the app while the synced Forge waits for iCloud at launch. */
export function ForgeReadinessScreen() {
  const { status, message } = useForgeReadinessStore();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const reconnect = async (enabled: boolean) => {
    setBusy(true);
    setError(null);
    try {
      await useForgeStore.getState().setSyncedForge(enabled);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
    }
  };

  if (status !== 'unavailable') {
    return (
      <div
        className="forge-readiness flex items-center justify-center"
        style={{ ...SCREEN, color: 'var(--text-muted)' }}
      >
        <DotLoader label="Opening your iCloud Forge" />
      </div>
    );
  }

  return (
    <div className="forge-readiness flex items-center justify-center" style={SCREEN}>
      <div className="flex max-w-sm flex-col items-center gap-3 text-center" role="alert">
        <h1 className="text-base font-medium" style={{ color: 'var(--text-primary)' }}>
          iCloud isn&apos;t available right now
        </h1>
        {(error ?? message) && (
          <p className="text-sm" style={{ color: 'var(--text-muted)' }}>
            {error ?? message}
          </p>
        )}
        <div className="flex flex-wrap justify-center gap-2">
          <button
            type="button"
            className="btn btn-primary min-h-11 focus-ring"
            disabled={busy}
            onClick={() => void reconnect(true)}
          >
            {busy ? 'Connecting…' : 'Try again'}
          </button>
          <button
            type="button"
            className="btn min-h-11 focus-ring"
            disabled={busy}
            onClick={() => void reconnect(false)}
          >
            Use local Forge
          </button>
        </div>
      </div>
    </div>
  );
}
