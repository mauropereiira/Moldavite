import { useState } from 'react';
import { FolderOpen } from 'lucide-react';
import { open } from '@tauri-apps/plugin-dialog';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { useToast } from '@/hooks/useToast';
import { safeInvoke } from '@/lib/ipc';
import { useForgeStore } from '@/stores/forgeStore';

interface FolderPreview {
  path: string;
  selectedForge: string | null;
  names: string[];
  active: string;
}

export function ForgeFolderPicker({ label }: { label: string }) {
  const toast = useToast();
  const [preview, setPreview] = useState<FolderPreview | null>(null);
  const [busy, setBusy] = useState(false);

  const pick = async () => {
    setBusy(true);
    try {
      const path = await open({
        directory: true,
        title: 'Choose the folder containing your Forges',
      });
      if (typeof path === 'string')
        setPreview(await safeInvoke<FolderPreview>('preview_forges_folder', { path }));
    } catch (error) {
      toast.error(String(error));
    } finally {
      setBusy(false);
    }
  };
  const apply = async () => {
    if (!preview) return;
    setBusy(true);
    try {
      await useForgeStore.getState().setForgesRoot(preview.path);
    } catch (error) {
      toast.error(String(error));
    } finally {
      setBusy(false);
      setPreview(null);
    }
  };

  return (
    <>
      <button type="button" className="settings-btn" onClick={pick} disabled={busy}>
        <FolderOpen aria-hidden="true" className="w-4 h-4" />
        {label}
      </button>
      {preview && (
        <ConfirmDialog
          title={
            preview.selectedForge
              ? `“${preview.selectedForge}” is a Forge. Use its parent?`
              : 'Change the Forges folder?'
          }
          message={`${preview.path} contains ${preview.names.length ? 'these Forges: ' + preview.names.join(', ') : 'no Forges'}. Moldavite will open ${preview.active} and create Default if missing. No files move. Keep files available offline. Edit on one device at a time. Deletions sync too.`}
          confirmLabel={preview.selectedForge ? 'Use parent folder' : 'Use this folder'}
          onConfirm={apply}
          onCancel={() => setPreview(null)}
          busy={busy}
        />
      )}
    </>
  );
}
