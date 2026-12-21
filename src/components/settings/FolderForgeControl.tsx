import { useState } from 'react';
import { useForgeStore, type Forge } from '@/stores/forgeStore';
import { useToast } from '@/hooks/useToast';
import { InfoTooltip } from './common/InfoTooltip';

const LABEL = 'Forges in Files';
const INFO =
  'Open a Forge from any folder in Files: On My iPhone, iCloud Drive, Dropbox, OneDrive, Google Drive, a USB drive or a server. To use the same Forges on a Mac, choose the folder the Mac keeps them in.';

interface Location {
  id: string;
  name: string;
  forges: Forge[];
  /** Forges of the folder it no longer holds, the open one among them. */
  missing: Forge[];
  unavailable?: string;
}

function locationsOf(forges: Forge[]): Location[] {
  const byId = new Map<string, Location>();
  for (const forge of forges) {
    if (!forge.locationId) continue;
    const location = byId.get(forge.locationId) ?? {
      id: forge.locationId,
      name: forge.location ?? forge.name,
      forges: [],
      missing: [],
    };
    if (forge.unavailable && forge.path) location.missing.push(forge);
    else if (forge.unavailable) location.unavailable = forge.unavailable;
    else location.forges.push(forge);
    byId.set(forge.locationId, location);
  }
  return [...byId.values()];
}

/**
 * iPhone and iPad: open, create, re-link or forget Forges in folders picked in
 * Files. It draws its own Settings row so Manage Forges can show it without
 * pulling every Settings label in; settingsMap.test checks the label matches.
 */
export default function FolderForgeControl() {
  const { forges, pickFolderForge, forgetFolderForge } = useForgeStore();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [naming, setNaming] = useState(false);
  const [name, setName] = useState('');
  const toast = useToast();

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

  const open = () =>
    run(async () => {
      const found = await pickFolderForge({ action: 'open' });
      if (found.length > 1) {
        toast.success(
          `Added ${found.length} Forges from “${found[0].location}”. Choose one in the Forge switcher.`
        );
      }
    });

  const create = () => {
    const trimmed = name.trim();
    if (!trimmed) return;
    void run(async () => {
      const made = await pickFolderForge({ action: 'create', name: trimmed });
      if (made.length > 0) {
        setNaming(false);
        setName('');
      }
    });
  };

  const locations = locationsOf(forges);

  return (
    <div className="settings-row" data-setting="folder-forges">
      <div className="settings-row-text">
        <div className="settings-row-label">
          <span>{LABEL}</span>
          <InfoTooltip label={LABEL} text={INFO} />
        </div>
        {locations.length > 0 && (
          <ul className="settings-row-note flex flex-col gap-2" aria-label="Folders">
            {locations.map((location) => (
              <li key={location.id} className="flex flex-wrap items-center gap-2">
                <span className="min-w-0 truncate" style={{ color: 'var(--text-primary)' }}>
                  {location.name}
                </span>
                <span role={location.unavailable ? 'alert' : undefined}>
                  {location.unavailable
                    ? 'Not available'
                    : location.forges.length === 1 && location.forges[0].name === location.name
                      ? 'Forge'
                      : `${location.forges.length} ${location.forges.length === 1 ? 'Forge' : 'Forges'}`}
                </span>
                {location.missing.map((forge) => (
                  <span key={forge.id ?? forge.name} role="alert" className="basis-full">
                    {forge.unavailable}
                  </span>
                ))}
                <button
                  type="button"
                  className="settings-link pad-hover-inline min-h-11"
                  disabled={busy}
                  onClick={() =>
                    void run(() => pickFolderForge({ action: 'replace', location: location.id }))
                  }
                >
                  Choose again
                </button>
                <button
                  type="button"
                  className="settings-link pad-hover-inline min-h-11"
                  disabled={busy}
                  onClick={() => void run(() => forgetFolderForge(location.id))}
                >
                  Remove
                </button>
              </li>
            ))}
          </ul>
        )}
        {naming && (
          <div className="settings-row-note flex items-center gap-2">
            <input
              type="text"
              value={name}
              onChange={(event) => setName(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === 'Enter') create();
                if (event.key === 'Escape') {
                  event.stopPropagation();
                  setNaming(false);
                  setName('');
                }
              }}
              placeholder="Forge name"
              aria-label="Name of the new Forge"
              autoFocus
              className="min-h-11 flex-1 px-2 py-1 text-sm border bg-transparent"
              style={{ borderColor: 'var(--border-default)', color: 'var(--text-primary)' }}
            />
            <button
              type="button"
              className="settings-btn min-h-11"
              disabled={busy || !name.trim()}
              onClick={create}
            >
              Choose folder…
            </button>
          </div>
        )}
        {error && (
          <div className="settings-row-note" role="alert">
            {error}
          </div>
        )}
      </div>
      <div className="settings-row-control flex flex-wrap gap-2">
        <button
          type="button"
          className="settings-btn min-h-11"
          disabled={busy}
          onClick={() => void open()}
        >
          Open folder…
        </button>
        <button
          type="button"
          className="settings-btn min-h-11"
          disabled={busy}
          aria-expanded={naming}
          onClick={() => setNaming((value) => !value)}
        >
          Create Forge in folder…
        </button>
      </div>
    </div>
  );
}
