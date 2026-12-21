import { useState } from 'react';
import { isMobilePlatform } from '@/lib/platform';
import { settleOwedWritesFor } from '@/lib/autosaveFlush';
import { safeInvoke } from '@/lib/ipc';
import { join } from '@tauri-apps/api/path';
import { open } from '@/lib/nativeDialog';
import { exportSingleNote, exportNoteToPdf, stripMarkdown, noteFileBackendPath } from '@/lib';
import { useNoteStore } from '@/stores';
import { useNoteSelectionStore } from '@/stores';
import { usePdfExportStore } from '@/stores';
import { useToast } from '@/hooks/useToast';
import type { NoteFile } from '@/types';
import { DialogSurface } from '@/components/ui/DialogSurface';
import { CloseButton } from '@/components/ui/CloseButton';
import { WifiSendSheet } from '@/components/settings/WifiTransfer';

type BulkFormat = 'markdown' | 'pdf' | 'plaintext';

interface BulkExportModalProps {
  isOpen: boolean;
  onClose: () => void;
}

export function BulkExportModal({ isOpen, onClose }: BulkExportModalProps) {
  const [format, setFormat] = useState<BulkFormat>('markdown');
  const [busy, setBusy] = useState(false);
  const [wifiPaths, setWifiPaths] = useState<string[] | null>(null);
  const toast = useToast();

  if (!isOpen) return null;

  if (wifiPaths) {
    return (
      <WifiSendSheet
        paths={wifiPaths}
        onClose={() => {
          setWifiPaths(null);
          onClose();
        }}
      />
    );
  }

  const handleWifi = () => {
    const selectedIds = useNoteSelectionStore.getState().selectedIds;
    const targets = useNoteStore.getState().notes.filter((n) => selectedIds.has(n.path));
    if (targets.length === 0) return;
    if (targets.some((note) => note.isLocked)) {
      toast.error('Unlock the selected notes before sending');
      return;
    }
    setWifiPaths(targets.map((note) => note.path));
  };

  const handleExport = async () => {
    // Snapshot selection + notes at click time so the loop is deterministic
    // even if the user clears selection mid-export.
    const selectedIds = useNoteSelectionStore.getState().selectedIds;
    const allNotes = useNoteStore.getState().notes;
    const targets: NoteFile[] = allNotes.filter((n) => selectedIds.has(n.path));
    if (targets.length === 0) {
      onClose();
      return;
    }

    if (targets.some((note) => note.isLocked)) {
      toast.error('Unlock the selected notes before exporting');
      return;
    }

    if (isMobilePlatform()) {
      setBusy(true);
      try {
        const { exportMobileSelection } = await import('@/lib/mobileNoteExport');
        if (await exportMobileSelection(targets.map((note) => note.path))) {
          toast.success(`Exported ${targets.length} notes`);
          onClose();
        }
      } catch (error) {
        toast.error(`Export failed: ${String(error)}`);
      } finally {
        setBusy(false);
      }
      return;
    }

    let destDir: string | string[] | null;
    try {
      destDir = await open({
        title: 'Choose export folder',
        directory: true,
        multiple: false,
      });
    } catch (error) {
      console.error('[BulkExportModal] folder picker failed:', error);
      toast.error('Failed to open folder picker');
      return;
    }
    if (!destDir || typeof destDir !== 'string') {
      // User cancelled.
      return;
    }
    try {
      await settleOwedWritesFor('Export');
    } catch (error) {
      toast.error(String(error));
      return;
    }
    const folder = destDir;
    setBusy(true);

    const used = new Set<string>();
    const safeStem = (note: NoteFile): string => {
      const base = noteFileBackendPath(note)
        .replace(/\.md$/, '')
        .replace(/[\\/:*?"<>|]/g, '_');
      let stem = base;
      for (let suffix = 2; used.has(stem.normalize().toLowerCase()); suffix++) {
        stem = `${base} (${suffix})`;
      }
      used.add(stem.normalize().toLowerCase());
      return stem;
    };

    let succeeded = 0;
    const failures: string[] = [];

    // PDF options — reuse the user's last-saved page size / margin so the
    // bulk path stays one click and matches single-note PDF exports.
    const { pageSize, margin } = usePdfExportStore.getState();

    for (const note of targets) {
      const stem = safeStem(note);
      // Every branch has to address the note the same way the backend does —
      // a bare name resolves to notes/<name>.md and silently exports whatever
      // unrelated root note shares that basename.
      const backendPath = noteFileBackendPath(note);
      try {
        const extension = format === 'markdown' ? 'md' : format === 'plaintext' ? 'txt' : 'pdf';
        const destination = await join(folder, `${stem}.${extension}`);
        const category = note.isWeekly ? 'weekly' : note.isDaily ? 'daily' : 'notes';
        const body = await safeInvoke<string>('check_bulk_export', {
          path: `${category}/${backendPath}`,
          destination,
        });
        const exclusive = `bulk:${destination}`;
        if (format === 'markdown') {
          await exportSingleNote(
            backendPath,
            exclusive,
            note.isDaily || false,
            note.isWeekly || false
          );
        } else if (format === 'plaintext') {
          await safeInvoke('write_binary_file', {
            path: exclusive,
            contents: Array.from(new globalThis.TextEncoder().encode(stripMarkdown(body))),
            extension: 'txt',
          });
        } else {
          await exportNoteToPdf(stem, body, exclusive, { pageSize, margin });
        }
        succeeded += 1;
      } catch (error) {
        console.error('[BulkExportModal] export failed for', backendPath, error);
        failures.push(note.name);
      }
    }

    setBusy(false);
    onClose();

    if (failures.length === 0) {
      toast.success(`Exported ${succeeded} note${succeeded === 1 ? '' : 's'}`);
    } else if (succeeded === 0) {
      toast.error(`Skipped ${failures.length}. Check for locked notes or existing files.`);
    } else {
      toast.error(`Exported ${succeeded}, failed ${failures.length}`);
    }
  };

  const count = useNoteSelectionStore.getState().selectedIds.size;

  return (
    <div
      className="fixed inset-0 modal-backdrop-dark flex items-center justify-center z-[9999] modal-backdrop-enter"
      onClick={(e) => {
        if (e.target === e.currentTarget && !busy) onClose();
      }}
    >
      <DialogSurface
        onEscape={busy ? undefined : onClose}
        aria-labelledby="bulk-export-title"
        className="modal-elevated modal-content-enter p-6 max-w-sm mx-4 w-full"
        style={{ borderRadius: 'var(--radius-md)' }}
      >
        <div className="dialog-head">
          <h3
            id="bulk-export-title"
            className="text-base font-semibold mb-1"
            style={{ color: 'var(--text-primary)' }}
          >
            Export {count} note{count === 1 ? '' : 's'}
          </h3>
          <CloseButton onClick={onClose} label="Close" disabled={busy} />
        </div>
        <p className="text-xs mb-4" style={{ color: 'var(--text-muted)' }}>
          {isMobilePlatform()
            ? 'Save Markdown notes and folders in a ZIP. Images are excluded.'
            : "You'll be asked for a destination folder next. Existing files are skipped."}
        </p>

        {!isMobilePlatform() && (
          <div className="space-y-2 mb-6">
            {(
              [
                { value: 'markdown', label: 'Markdown (.md)' },
                { value: 'plaintext', label: 'Plaintext (.txt)' },
                { value: 'pdf', label: 'PDF (.pdf)' },
              ] as Array<{ value: BulkFormat; label: string }>
            ).map((opt) => (
              <label
                key={opt.value}
                className="flex items-center gap-2 px-2 py-1.5 rounded cursor-pointer"
                style={{
                  backgroundColor: format === opt.value ? 'var(--hover-overlay)' : 'transparent',
                }}
              >
                <input
                  type="radio"
                  name="bulk-export-format"
                  value={opt.value}
                  checked={format === opt.value}
                  onChange={() => setFormat(opt.value)}
                  disabled={busy}
                />
                <span className="text-sm" style={{ color: 'var(--text-primary)' }}>
                  {opt.label}
                </span>
              </label>
            ))}
          </div>
        )}

        <div className="flex justify-end gap-2 flex-wrap">
          <button onClick={onClose} className="btn focus-ring" disabled={busy}>
            Cancel
          </button>
          <button onClick={handleWifi} className="btn focus-ring" disabled={busy}>
            Send over Wi-Fi…
          </button>
          <button onClick={handleExport} className="btn btn-primary focus-ring" disabled={busy}>
            {busy ? 'Exporting…' : isMobilePlatform() ? 'Save ZIP' : 'Choose folder'}
          </button>
        </div>
      </DialogSurface>
    </div>
  );
}
