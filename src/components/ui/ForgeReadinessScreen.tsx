import { useState, type CSSProperties } from 'react';
import { useForgeStore } from '@/stores/forgeStore';
import { isFolderForgeId, useForgeReadinessStore } from '@/lib/forgeReadiness';
import { getActiveForgeName } from '@/lib/forgeStorage';
import { DotLoader } from './DotLoader';

// Rendered straight into #root, which has no height of its own: `h-full`
// collapsed to the content and left it at the top, under the status bar.
const SCREEN: CSSProperties = {
  boxSizing: 'border-box',
  height: '100vh',
  padding: 'max(24px, env(safe-area-inset-top)) 24px max(24px, env(safe-area-inset-bottom))',
};

/**
 * Stands in for the app while the synced Forge waits for iCloud at launch, or
 * when a Forge's folder from Files can't be opened. It never falls back to
 * another Forge on its own: the person chooses the folder again or switches.
 */
export function ForgeReadinessScreen() {
  const { status, message, locationId } = useForgeReadinessStore();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // The cached name can be the previous Forge's until the list loads; the
  // backend names the folder when it is the one that's unavailable.
  const folder = locationId !== null || isFolderForgeId(getActiveForgeName());

  const run = async (action: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    try {
      await action();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
    }
  };
  const reconnect = (enabled: boolean) =>
    run(() => useForgeStore.getState().setSyncedForge(enabled));
  const chooseFolderAgain = () =>
    run(() =>
      locationId
        ? useForgeStore.getState().pickFolderForge({ action: 'replace', location: locationId })
        : useForgeStore.getState().pickFolderForge({ action: 'open' })
    );

  if (status !== 'unavailable') {
    return (
      <div
        className="forge-readiness flex items-center justify-center"
        style={{ ...SCREEN, color: 'var(--text-muted)' }}
      >
        <DotLoader label={folder ? 'Opening your Forge' : 'Opening your iCloud Forge'} />
      </div>
    );
  }

  return (
    <div className="forge-readiness flex items-center justify-center" style={SCREEN}>
      <div className="flex max-w-sm flex-col items-center gap-3 text-center" role="alert">
        <h1 className="text-base font-medium" style={{ color: 'var(--text-primary)' }}>
          {folder ? "This Forge's folder isn't available" : "iCloud isn't available right now"}
        </h1>
        {(error ?? message) && (
          <p className="text-sm" style={{ color: 'var(--text-muted)' }}>
            {error ?? message}
          </p>
        )}
        <div className="flex flex-wrap justify-center gap-2">
          {folder ? (
            <button
              type="button"
              className="btn btn-primary min-h-11 focus-ring"
              disabled={busy}
              onClick={() => void chooseFolderAgain()}
            >
              Choose the folder again
            </button>
          ) : (
            <button
              type="button"
              className="btn btn-primary min-h-11 focus-ring"
              disabled={busy}
              onClick={() => void reconnect(true)}
            >
              {busy ? 'Connecting…' : 'Try again'}
            </button>
          )}
          <button
            type="button"
            className="btn min-h-11 focus-ring"
            disabled={busy}
            onClick={() => void reconnect(false)}
          >
            {folder ? 'Use a Forge on this device' : 'Use local Forge'}
          </button>
        </div>
      </div>
    </div>
  );
}
