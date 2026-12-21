import { useLayoutEffect, useRef, useState } from 'react';
import { Download, Upload, Lock, Shield, Eye, EyeOff, Wifi } from 'lucide-react';
import { createPortal } from 'react-dom';
import { settleOwedWritesFor } from '@/lib/autosaveFlush';
import { useForgeStore } from '@/stores/forgeStore';
import { safeInvoke as invoke } from '@/lib/ipc';
import { exportDocument } from '@/lib/exportDocument';
import {
  pickDocument,
  previewForge,
  importForge,
  plural,
  summary,
  type Counts,
  type Destination,
  type Preview,
  type Source,
} from '@/lib/transfer/forgeTransfer';
import { useToast } from '@/hooks/useToast';
import { namespacedKey } from '@/lib/forgeStorage';
import { DotLoader } from '@/components/ui/DotLoader';
import { DialogSurface } from '@/components/ui/DialogSurface';
import { CloseButton } from '@/components/ui/CloseButton';
import { isMobilePlatform } from '@/lib/platform';
import { Group, Row } from './common';
import { ImportSection } from './sections/ImportSection';
import FolderForgeControl from './FolderForgeControl';
import { DangerZone } from './sections/DangerZone';
import { WifiReceiveSheet, WifiSendSheet } from './WifiTransfer';
import { discardReceived } from '@/lib/transfer/wifiTransfer';

// Per-Forge keys are namespaced (`<key>:<forge>`) and address the active
// Forge's slot. Resolved per call, never once at module load: the active-Forge
// cache is populated after this module is imported, so a captured key would
// name whichever Forge was active before the last switch.
const settingsLsKeys = (): string[] => [
  'moldavite-calendar',
  'moldavite-settings',
  'moldavite-theme',
  namespacedKey('moldavite-folders'),
  namespacedKey('moldavite-recent-notes'),
];

const SETTINGS_EXPORT_VERSION = 1;

interface SettingsExportPayload {
  app: 'moldavite';
  kind: 'settings';
  version: number;
  exportedAt: string;
  entries: Record<string, string>;
}

/**
 * Data tab: plain ZIP export and import, encrypted backup export and import,
 * JSON settings export and import (frontend-only: serialises the
 * `moldavite-*` localStorage keys without touching the backend), then the
 * Obsidian importer and the Delete all notes danger zone folded below.
 */
export function SettingsData() {
  const toast = useToast();

  const [isExportingNotes, setIsExportingNotes] = useState(false);
  const [isImportingNotes, setIsImportingNotes] = useState(false);
  const [isExportingBackup, setIsExportingBackup] = useState(false);
  const [isImportingBackup, setIsImportingBackup] = useState(false);
  const [isExportingSettings, setIsExportingSettings] = useState(false);
  const [isImportingSettings, setIsImportingSettings] = useState(false);

  const [pending, setPending] = useState<{ source: Source; preview: Preview } | null>(null);
  const [destination, setDestination] = useState<Destination>('new');
  const [confirming, setConfirming] = useState(false);
  const backButton = useRef<HTMLButtonElement>(null);
  useLayoutEffect(() => {
    if (confirming) backButton.current?.focus();
  }, [confirming]);
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<Counts | null>(null);
  useLayoutEffect(() => {
    if (result) document.getElementById('settings-data-import-title')?.focus();
  }, [result]);
  const [error, setError] = useState('');
  const preview = pending?.preview;
  const [showEncryptedExport, setShowEncryptedExport] = useState(false);
  const [exportPw, setExportPw] = useState('');
  const [exportPwConfirm, setExportPwConfirm] = useState('');
  const [showExportPw, setShowExportPw] = useState(false);

  const [showEncryptedImport, setShowEncryptedImport] = useState(false);
  const [pendingBackupPath, setPendingBackupPath] = useState<string | null>(null);
  const [importPw, setImportPw] = useState('');
  const [showImportPw, setShowImportPw] = useState(false);
  const [wifi, setWifi] = useState<'send' | 'receive' | null>(null);

  const handleExportNotes = async (share = false) => {
    try {
      setIsExportingNotes(true);
      if (!(await exportDocument({ kind: 'notes' }, share))) return;
      toast.success('Notes exported successfully');
    } catch (error) {
      console.error('[SettingsData] export notes failed:', error);
      toast.error(`Export failed: ${String(error)}`);
    } finally {
      setIsExportingNotes(false);
    }
  };

  const cancel = () => {
    if (pending?.source.received && !result) void discardReceived();
    setPending(null);
    setResult(null);
    setError('');
    setConfirming(false);
    setDestination('new');
  };
  const showPreview = async (source: Source) => {
    const preview = await previewForge(source);
    setPending({ source, preview });
  };
  const handleReceived = async () => {
    setWifi(null);
    try {
      await showPreview({ path: 'Wi-Fi', received: true });
    } catch (error) {
      void discardReceived();
      toast.error(`Cannot preview the received notes: ${String(error)}`);
    }
  };
  const handleSelectZip = async () => {
    try {
      setIsImportingNotes(true);
      const path = await pickDocument('Import Forge', 'zip');
      if (typeof path === 'string') await showPreview({ path });
    } catch (error) {
      toast.error(`Cannot preview archive: ${String(error)}`);
    } finally {
      setIsImportingNotes(false);
    }
  };
  const handleImport = async () => {
    if (!pending) return;
    setBusy(true);
    setError('');
    try {
      const counts = await importForge(pending.source, destination, pending.preview);
      setPending({ ...pending, source: { path: pending.source.path } });
      setResult(counts);
    } catch (error) {
      setError(String(error));
      setConfirming(false);
    } finally {
      setBusy(false);
    }
  };
  const stayHere = () => {
    cancel();
    useForgeStore
      .getState()
      .loadForges()
      .catch((error) => toast.error(String(error)));
  };
  const finish = async () => {
    if (!pending) return;
    setBusy(true);
    try {
      if (destination === 'new') await useForgeStore.getState().switchTo(pending.preview.newName);
      else {
        await settleOwedWritesFor('Reload');
        window.location.reload();
      }
    } catch (error) {
      setError(String(error));
    } finally {
      setBusy(false);
    }
  };

  const handleEncryptedExport = async () => {
    if (exportPw.length < 8) {
      toast.error('Password must be at least 8 characters');
      return;
    }
    if (exportPw !== exportPwConfirm) {
      toast.error('Passwords do not match');
      return;
    }
    try {
      setIsExportingBackup(true);
      setShowEncryptedExport(false);
      if (!(await exportDocument({ kind: 'backup', password: exportPw }))) return;
      toast.success('Encrypted backup created');
    } catch (error) {
      console.error('[SettingsData] encrypted export failed:', error);
      toast.error(`Encrypted export failed: ${String(error)}`);
    } finally {
      setIsExportingBackup(false);
      setExportPw('');
      setExportPwConfirm('');
    }
  };

  const handleSelectBackup = async () => {
    try {
      const selected = await pickDocument('Import encrypted backup', 'moldavite-backup');
      if (selected && typeof selected === 'string') {
        setPendingBackupPath(selected);
        setImportPw('');
        setShowImportPw(false);

        setShowEncryptedImport(true);
      }
    } catch (error) {
      console.error('[SettingsData] select backup failed:', error);
      toast.error(`Failed to open file picker: ${String(error)}`);
    }
  };

  const handleEncryptedImport = async () => {
    if (!pendingBackupPath) return;
    try {
      setIsImportingBackup(true);
      setShowEncryptedImport(false);
      setPendingBackupPath(null);
      await showPreview({ path: pendingBackupPath, password: importPw });
    } catch (error) {
      console.error('[SettingsData] encrypted import failed:', error);
      const msg = String(error);
      if (msg.includes('Decryption failed')) {
        toast.error('Incorrect password or corrupted backup file');
      } else {
        toast.error(`Encrypted import failed: ${msg}`);
      }
    } finally {
      setIsImportingBackup(false);
      setImportPw('');
    }
  };

  const handleExportSettings = async () => {
    try {
      setIsExportingSettings(true);
      const entries: Record<string, string> = {};
      for (const key of settingsLsKeys()) {
        const value = localStorage.getItem(key);
        if (value !== null) entries[key] = value;
      }
      const payload: SettingsExportPayload = {
        app: 'moldavite',
        kind: 'settings',
        version: SETTINGS_EXPORT_VERSION,
        exportedAt: new Date().toISOString(),
        entries,
      };
      if (!(await exportDocument({ kind: 'settings', json: JSON.stringify(payload, null, 2) })))
        return;
      toast.success('Settings exported successfully');
    } catch (error) {
      console.error('[SettingsData] export settings failed:', error);
      toast.error(`Export failed: ${String(error)}`);
    } finally {
      setIsExportingSettings(false);
    }
  };

  const handleImportSettings = async () => {
    try {
      const selected = await pickDocument('Import settings', 'json');
      if (!selected || typeof selected !== 'string') return;
      setIsImportingSettings(true);
      const raw = await invoke<string>('import_settings_json', { path: selected });
      let parsed: unknown;
      try {
        parsed = JSON.parse(raw);
      } catch {
        toast.error('Invalid JSON file');
        return;
      }
      const payload = parsed as Partial<SettingsExportPayload>;
      if (
        !payload ||
        payload.app !== 'moldavite' ||
        payload.kind !== 'settings' ||
        typeof payload.entries !== 'object' ||
        payload.entries === null
      ) {
        toast.error('Not a valid Moldavite settings file');
        return;
      }
      await settleOwedWritesFor('Import settings');
      let applied = 0;
      for (const key of settingsLsKeys()) {
        const value = (payload.entries as Record<string, unknown>)[key];
        if (typeof value === 'string') {
          localStorage.setItem(key, value);
          applied += 1;
        }
      }
      toast.success(`Imported ${applied} settings keys, reloading...`);
      window.location.reload();
    } catch (error) {
      console.error('[SettingsData] import settings failed:', error);
      toast.error(`Import failed: ${String(error)}`);
    } finally {
      setIsImportingSettings(false);
    }
  };

  return (
    <div className="settings-tab">
      {isMobilePlatform() && (
        <Group id="folders">
          <FolderForgeControl />
        </Group>
      )}

      <Group id="backups">
        <Row
          id="notes-zip"
          stack
          note="Import the ZIP on your other device to transfer notes, including daily and weekly notes, templates and images. Locked notes stay encrypted. Use an encrypted backup to protect images too."
        >
          <button
            onClick={() => handleExportNotes()}
            disabled={isExportingNotes}
            className="settings-btn mobile:min-h-11"
          >
            {isExportingNotes ? (
              <DotLoader label="Exporting notes" />
            ) : (
              <Download className="w-4 h-4" />
            )}
            {isExportingNotes ? 'Exporting...' : 'Export Forge'}
          </button>
          {isMobilePlatform() && (
            <button
              className="settings-btn mobile:min-h-11"
              disabled={isExportingNotes}
              onClick={() => handleExportNotes(true)}
            >
              Share Forge
            </button>
          )}
          <button
            onClick={handleSelectZip}
            disabled={isImportingNotes}
            className="settings-btn mobile:min-h-11"
          >
            {isImportingNotes ? (
              <DotLoader label="Importing notes" />
            ) : (
              <Upload className="w-4 h-4" />
            )}
            {isImportingNotes ? 'Importing...' : 'Import Forge'}
          </button>
        </Row>

        <Row id="wifi-transfer" stack>
          <button className="settings-btn mobile:min-h-11" onClick={() => setWifi('send')}>
            <Wifi className="w-4 h-4" aria-hidden="true" />
            Send over Wi-Fi…
          </button>
          <button className="settings-btn mobile:min-h-11" onClick={() => setWifi('receive')}>
            <Wifi className="w-4 h-4" aria-hidden="true" />
            Receive over Wi-Fi…
          </button>
        </Row>

        <Row id="encrypted-backup" stack>
          <button
            onClick={() => {
              setExportPw('');
              setExportPwConfirm('');
              setShowExportPw(false);
              setShowEncryptedExport(true);
            }}
            disabled={isExportingBackup}
            className="settings-btn mobile:min-h-11"
          >
            {isExportingBackup ? (
              <DotLoader label="Exporting encrypted backup" />
            ) : (
              <Lock className="w-4 h-4" />
            )}
            {isExportingBackup ? 'Exporting...' : 'Export encrypted backup'}
          </button>
          <button
            onClick={handleSelectBackup}
            disabled={isImportingBackup}
            className="settings-btn mobile:min-h-11"
          >
            {isImportingBackup ? (
              <DotLoader label="Importing encrypted backup" />
            ) : (
              <Upload className="w-4 h-4" />
            )}
            {isImportingBackup ? 'Importing...' : 'Import encrypted backup'}
          </button>
        </Row>

        <Row id="settings-file" stack>
          <button
            onClick={handleExportSettings}
            disabled={isExportingSettings}
            className="settings-btn mobile:min-h-11"
          >
            {isExportingSettings ? (
              <DotLoader label="Exporting settings" />
            ) : (
              <Download className="w-4 h-4" />
            )}
            {isExportingSettings ? 'Exporting...' : 'Export settings (.json)'}
          </button>
          <button
            onClick={handleImportSettings}
            disabled={isImportingSettings}
            className="settings-btn mobile:min-h-11"
          >
            {isImportingSettings ? (
              <DotLoader label="Importing settings" />
            ) : (
              <Upload className="w-4 h-4" />
            )}
            {isImportingSettings ? 'Importing...' : 'Import settings (.json)'}
          </button>
        </Row>
      </Group>

      {/* A phone has no folder picker for a vault. */}
      {!isMobilePlatform() && (
        <Group id="import">
          <ImportSection />
        </Group>
      )}

      <DangerZone />

      {wifi === 'send' && <WifiSendSheet onClose={() => setWifi(null)} />}
      {wifi === 'receive' && (
        <WifiReceiveSheet onClose={() => setWifi(null)} onReceived={handleReceived} />
      )}

      {pending &&
        preview &&
        createPortal(
          <div className="fixed inset-0 modal-backdrop-dark flex items-center justify-center z-[var(--z-dialog)] modal-backdrop-enter">
            <DialogSurface
              onEscape={
                busy ? undefined : result ? (destination === 'new' ? stayHere : finish) : cancel
              }
              aria-labelledby="settings-data-import-title"
              className="p-5 max-w-sm mx-4 max-h-[85dvh] overflow-auto modal-elevated modal-content-enter space-y-3 text-sm break-words"
              style={{ borderRadius: 'var(--radius-md)', color: 'var(--text-primary)' }}
            >
              <h3
                id="settings-data-import-title"
                tabIndex={-1}
                className="text-lg font-semibold outline-none"
              >
                {result
                  ? 'Import complete'
                  : confirming
                    ? `Replace notes in “${preview.currentName}”?`
                    : 'Import Forge'}
              </h3>
              <div role="status" className={result ? 'space-y-3' : 'sr-only'}>
                {result && (
                  <>
                    <p>
                      Imported into {destination === 'new' ? preview.newName : preview.currentName}.
                    </p>
                    <p>{summary(result)}</p>
                  </>
                )}
              </div>
              {result ? (
                <>
                  {result.warning && <p role="alert">{result.warning}</p>}
                  {result.skipped > 0 && <p>{plural(result.skipped, 'file')} skipped</p>}
                  <button
                    className="btn btn-primary w-full min-h-11"
                    disabled={busy}
                    onClick={finish}
                  >
                    {destination === 'new' ? `Open ${preview.newName}` : 'Reload Forge'}
                  </button>
                  {destination === 'new' && (
                    <button className="btn min-h-11 w-full" disabled={busy} onClick={stayHere}>
                      Stay in {preview.currentName}
                    </button>
                  )}
                </>
              ) : (
                <>
                  <p>{summary(preview.counts)}</p>
                  {preview.otherFiles > 0 && (
                    <p>
                      Includes {preview.otherFiles}{' '}
                      {preview.otherFiles === 1
                        ? 'file that isn’t a note'
                        : 'files that aren’t notes'}
                      .
                    </p>
                  )}
                  {preview.selection && preview.otherFiles === 0 && (
                    <p>This selection contains Markdown only. Images are excluded.</p>
                  )}
                  {preview.legacy && <p>Older ZIP. It may contain only part of a Forge.</p>}
                  {confirming ? (
                    <p role="alert" style={{ color: 'var(--error)' }}>
                      This removes {preview.currentNotes === 1 ? 'the' : 'all'}{' '}
                      {plural(preview.currentNotes, 'existing note file')} and{' '}
                      {plural(preview.currentImages, 'image')}, then installs the archive. Matching
                      templates will be overwritten. You can’t undo this.
                    </p>
                  ) : (
                    <fieldset disabled={busy}>
                      <legend className="font-medium">Destination</legend>
                      {(
                        [
                          ['new', `New Forge “${preview.newName}”`],
                          ['merge', `Merge into “${preview.currentName}”`],
                          ['replace', `Replace in “${preview.currentName}”`],
                        ] as const
                      ).map(([mode, label]) => (
                        <label
                          key={mode}
                          className="flex items-center gap-2 min-h-11 cursor-pointer"
                        >
                          <input
                            type="radio"
                            name="destination"
                            checked={destination === mode}
                            disabled={mode === 'replace' && !preview.canReplace}
                            onChange={() => setDestination(mode)}
                          />
                          {label}
                        </label>
                      ))}
                      <p style={{ color: 'var(--text-secondary)' }}>
                        {plural(preview.conflicts, 'conflict')} in {preview.currentName}. Merge
                        skips existing files and stops if images differ.
                      </p>
                      {!preview.canReplace && <p>Replace requires a Forge archive with notes.</p>}
                    </fieldset>
                  )}
                  <div className="flex justify-end gap-3">
                    <button
                      className="btn min-h-11"
                      disabled={busy}
                      ref={backButton}
                      onClick={confirming ? () => setConfirming(false) : cancel}
                    >
                      {confirming ? 'Back' : 'Cancel'}
                    </button>
                    <button
                      className={`btn min-h-11 ${confirming ? 'btn-danger' : 'btn-primary'}`}
                      disabled={busy}
                      onClick={() =>
                        destination === 'replace' && !confirming
                          ? setConfirming(true)
                          : handleImport()
                      }
                    >
                      {busy
                        ? 'Importing…'
                        : confirming
                          ? 'Replace all'
                          : destination === 'replace'
                            ? 'Review replacement'
                            : 'Import'}
                    </button>
                  </div>
                </>
              )}
              {error && (
                <p role="alert" className="settings-error">
                  {error}
                </p>
              )}
            </DialogSurface>
          </div>,
          document.body
        )}

      {/* Encrypted export: password prompt */}
      {showEncryptedExport && (
        <div className="fixed inset-0 modal-backdrop-dark flex items-center justify-center z-[60] modal-backdrop-enter">
          <DialogSurface
            onEscape={() => {
              setShowEncryptedExport(false);
              setExportPw('');
              setExportPwConfirm('');
            }}
            aria-labelledby="settings-data-encrypted-export-title"
            className="p-6 max-w-sm mx-4 max-h-[85dvh] overflow-auto modal-elevated modal-content-enter"
            style={{
              backgroundColor: 'transparent',
              borderRadius: 'var(--radius-md)',
            }}
          >
            <div className="flex items-center gap-3 mb-4">
              <div
                className="w-10 h-10 flex items-center justify-center"
                style={{ backgroundColor: 'transparent' }}
              >
                <Shield className="w-5 h-5" style={{ color: 'var(--accent-primary)' }} />
              </div>
              <div>
                <h3
                  id="settings-data-encrypted-export-title"
                  className="text-lg font-semibold"
                  style={{ color: 'var(--text-primary)' }}
                >
                  Create encrypted backup
                </h3>
                <p className="text-xs" style={{ color: 'var(--text-tertiary)' }}>
                  AES-256 encrypted archive
                </p>
              </div>
              <CloseButton
                onClick={() => {
                  setShowEncryptedExport(false);
                  setExportPw('');
                  setExportPwConfirm('');
                }}
                label="Close"
                className="ml-auto self-start mobile:min-w-11 mobile:min-h-11"
              />
            </div>
            <div className="space-y-3 mb-4">
              <div>
                <label className="text-xs mb-1.5 block" style={{ color: 'var(--text-tertiary)' }}>
                  Password (minimum 8 characters)
                </label>
                <div className="relative">
                  <input
                    type={showExportPw ? 'text' : 'password'}
                    value={exportPw}
                    onChange={(e) => setExportPw(e.target.value)}
                    placeholder="Enter password"
                    className="mobile:min-h-11 w-full px-3 py-2 pr-10 text-sm focus:outline-none focus:ring-2"
                    style={{
                      backgroundColor: 'transparent',
                      border: '1px solid var(--border-default)',
                      borderRadius: 'var(--radius-sm)',
                      color: 'var(--text-primary)',
                    }}
                    autoFocus
                  />
                  <button
                    type="button"
                    onClick={() => setShowExportPw(!showExportPw)}
                    className="absolute right-2 top-1/2 -translate-y-1/2 p-1 mobile:min-h-11 mobile:min-w-11 mobile:grid mobile:place-items-center"
                    style={{ color: 'var(--text-muted)' }}
                    aria-label={showExportPw ? 'Hide password' : 'Show password'}
                  >
                    {showExportPw ? <EyeOff className="w-4 h-4" /> : <Eye className="w-4 h-4" />}
                  </button>
                </div>
              </div>
              <div>
                <label className="text-xs mb-1.5 block" style={{ color: 'var(--text-tertiary)' }}>
                  Confirm Password
                </label>
                <input
                  type={showExportPw ? 'text' : 'password'}
                  value={exportPwConfirm}
                  onChange={(e) => setExportPwConfirm(e.target.value)}
                  placeholder="Confirm password"
                  className="mobile:min-h-11 w-full px-3 py-2 text-sm focus:outline-none focus:ring-2"
                  style={{
                    backgroundColor: 'transparent',
                    border: '1px solid var(--border-default)',
                    borderRadius: 'var(--radius-sm)',
                    color: 'var(--text-primary)',
                  }}
                />
              </div>
            </div>
            <div
              className="p-3 mb-4"
              style={{
                backgroundColor: 'transparent',
                borderRadius: 'var(--radius-sm)',
                border: '1px solid var(--warning)',
              }}
            >
              <p className="text-xs" style={{ color: 'var(--warning)' }}>
                <strong>Warning:</strong> If you forget this password, your backup cannot be
                recovered.
              </p>
            </div>
            <div className="flex justify-end gap-3">
              <button
                onClick={() => {
                  setShowEncryptedExport(false);
                  setExportPw('');
                  setExportPwConfirm('');
                }}
                className="mobile:min-h-11 px-3 py-1.5 text-sm font-medium transition-colors"
                style={{
                  backgroundColor: 'transparent',
                  borderRadius: 'var(--radius-sm)',
                  color: 'var(--text-secondary)',
                }}
              >
                Cancel
              </button>
              <button
                onClick={handleEncryptedExport}
                disabled={exportPw.length < 8 || exportPw !== exportPwConfirm}
                className="mobile:min-h-11 px-3 py-1.5 text-sm font-medium transition-colors disabled:opacity-50"
                style={{
                  backgroundColor: 'transparent',
                  borderRadius: 'var(--radius-sm)',
                }}
              >
                Create Backup
              </button>
            </div>
          </DialogSurface>
        </div>
      )}

      {showEncryptedImport && (
        <div className="fixed inset-0 modal-backdrop-dark flex items-center justify-center z-[60] modal-backdrop-enter">
          <DialogSurface
            onEscape={() => {
              setShowEncryptedImport(false);
              setPendingBackupPath(null);
              setImportPw('');
            }}
            aria-labelledby="settings-data-encrypted-import-title"
            className="p-6 max-w-sm mx-4 max-h-[85dvh] overflow-auto modal-elevated modal-content-enter"
            style={{
              backgroundColor: 'transparent',
              borderRadius: 'var(--radius-md)',
            }}
          >
            <div className="flex items-center gap-3 mb-4">
              <div
                className="w-10 h-10 flex items-center justify-center"
                style={{ backgroundColor: 'transparent' }}
              >
                <Lock className="w-5 h-5" style={{ color: 'var(--accent-primary)' }} />
              </div>
              <div>
                <h3
                  id="settings-data-encrypted-import-title"
                  className="text-lg font-semibold"
                  style={{ color: 'var(--text-primary)' }}
                >
                  Import encrypted backup
                </h3>
                <p className="text-xs" style={{ color: 'var(--text-tertiary)' }}>
                  Enter the password to decrypt
                </p>
              </div>
              <CloseButton
                onClick={() => {
                  setShowEncryptedImport(false);
                  setPendingBackupPath(null);
                  setImportPw('');
                }}
                label="Close"
                className="ml-auto self-start mobile:min-w-11 mobile:min-h-11"
              />
            </div>
            <div className="space-y-3 mb-4">
              <div>
                <label className="text-xs mb-1.5 block" style={{ color: 'var(--text-tertiary)' }}>
                  Password
                </label>
                <div className="relative">
                  <input
                    type={showImportPw ? 'text' : 'password'}
                    value={importPw}
                    onChange={(e) => setImportPw(e.target.value)}
                    placeholder="Enter password"
                    className="mobile:min-h-11 w-full px-3 py-2 pr-10 text-sm focus:outline-none focus:ring-2"
                    style={{
                      backgroundColor: 'transparent',
                      border: '1px solid var(--border-default)',
                      borderRadius: 'var(--radius-sm)',
                      color: 'var(--text-primary)',
                    }}
                    autoFocus
                  />
                  <button
                    type="button"
                    onClick={() => setShowImportPw(!showImportPw)}
                    className="absolute right-2 top-1/2 -translate-y-1/2 p-1 mobile:min-h-11 mobile:min-w-11 mobile:grid mobile:place-items-center"
                    style={{ color: 'var(--text-muted)' }}
                    aria-label={showImportPw ? 'Hide password' : 'Show password'}
                  >
                    {showImportPw ? <EyeOff className="w-4 h-4" /> : <Eye className="w-4 h-4" />}
                  </button>
                </div>
              </div>
            </div>
            <div className="flex justify-end gap-3">
              <button
                onClick={() => {
                  setShowEncryptedImport(false);
                  setPendingBackupPath(null);
                  setImportPw('');
                }}
                className="mobile:min-h-11 px-3 py-1.5 text-sm font-medium transition-colors"
                style={{
                  backgroundColor: 'transparent',
                  borderRadius: 'var(--radius-sm)',
                  color: 'var(--text-secondary)',
                }}
              >
                Cancel
              </button>
              <button
                onClick={handleEncryptedImport}
                disabled={importPw.length === 0}
                className="mobile:min-h-11 px-3 py-1.5 text-sm font-medium transition-colors disabled:opacity-50"
                style={{
                  backgroundColor: 'transparent',
                  borderRadius: 'var(--radius-sm)',
                }}
              >
                Preview
              </button>
            </div>
          </DialogSurface>
        </div>
      )}
    </div>
  );
}
