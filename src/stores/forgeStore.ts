/**
 * Multi-Forge state — the list of available Forges and the active one.
 *
 * This store holds nothing across reloads. The backend is the source of
 * truth for which Forges exist and which one is active; calling
 * `loadForges` rehydrates from the backend on startup.
 * The synchronous active-Forge cache is updated only after backend selection so
 * namespaced stores never lead the durable configuration.
 */
import { create } from 'zustand';
import { safeInvoke } from '@/lib/ipc';
import {
  clearForgeStorage,
  getActiveForgeName,
  moveForgeStorage,
  rememberActiveForge,
} from '@/lib/forgeStorage';
import { settleOwedWritesFor } from '@/lib/autosaveFlush';
import { folderLocationOf } from '@/lib/forgeReadiness';

export interface Forge {
  id?: string;
  isSynced?: boolean;
  name: string;
  path: string;
  isActive: boolean;
  /** iOS: this local Forge is also the open folder Forge, or holds it. */
  openThroughFiles?: boolean;
  /** iOS: the folder picked in Files that holds this Forge. */
  location?: string;
  locationId?: string;
  /** Why that folder can't be opened right now. */
  unavailable?: string;
}

/** Open the Forge or Forges in a folder, make a Forge in it, or link it again after it moved. */
export type FolderPickIntent =
  { action: 'open' } | { action: 'create'; name: string } | { action: 'replace'; location: string };

interface ForgeState {
  forges: Forge[];
  active: string | null;
  forgesRoot: string | null;
  loading: boolean;
  switcherRequested: boolean;
  loadForges: () => Promise<void>;
  switchTo: (name: string) => Promise<void>;
  createForge: (name: string) => Promise<Forge>;
  renameForge: (oldName: string, newName: string) => Promise<Forge>;
  deleteForge: (name: string) => Promise<void>;
  setForgesRoot: (path: string) => Promise<string>;
  setSyncedForge: (enabled: boolean) => Promise<void>;
  /** Pick a folder in Files. Resolves to its Forges, or none if cancelled. */
  pickFolderForge: (intent: FolderPickIntent) => Promise<Forge[]>;
  forgetFolderForge: (location: string) => Promise<void>;
}

async function runForgeTransition<T>(transition: () => Promise<T>): Promise<T> {
  await settleOwedWritesFor('Forge change');

  const result = await transition();
  if (typeof window !== 'undefined') {
    window.location.reload();
  }
  return result;
}

export const useForgeStore = create<ForgeState>((set, get) => ({
  forges: [],
  active: null,
  forgesRoot: null,
  loading: false,
  switcherRequested: false,

  loadForges: async () => {
    set({ loading: true });
    try {
      const [forges, root] = await Promise.all([
        safeInvoke<Forge[]>('list_forges'),
        safeInvoke<string>('get_forges_root_path'),
      ]);
      const selected = forges.find((f) => f.isActive);
      const active = selected?.id ?? selected?.name ?? null;
      rememberActiveForge(active);
      set({ forges, active, forgesRoot: root, loading: false });
    } catch (e) {
      // List failure is non-fatal — UI just shows an empty switcher.
      set({ loading: false });
      throw e;
    }
  },

  switchTo: async (name) => {
    if (get().active === name) return;
    // The reload below never runs React cleanup, so a debounced edit would be
    // destroyed by the switch. Settle it first.
    await runForgeTransition(() => safeInvoke<string>('set_active_forge', { name }));
  },

  createForge: async (name) => {
    const created = await safeInvoke<Forge>('create_forge', { name });
    await get().loadForges();
    return created;
  },

  renameForge: async (oldName, newName) => {
    const rename = async () => {
      const updated = await safeInvoke<Forge>('rename_forge', {
        oldName,
        newName,
      });
      moveForgeStorage(oldName, newName);
      return updated;
    };
    if (get().active === oldName) {
      // Live stores and a pending edit still address the old name, so reload.
      return await runForgeTransition(async () => {
        const updated = await rename();
        rememberActiveForge(newName);
        return updated;
      });
    }
    const updated = await rename();
    await get().loadForges();
    return updated;
  },

  deleteForge: async (name) => {
    await safeInvoke<void>('delete_forge', { name });
    clearForgeStorage(name);
    await get().loadForges();
  },

  setSyncedForge: async (enabled) => {
    await runForgeTransition(() => safeInvoke<string>('set_synced_forge_enabled', { enabled }));
  },

  setForgesRoot: async (path) => {
    return await runForgeTransition(() => safeInvoke<string>('set_forges_root', { path }));
  },

  pickFolderForge: async (intent) => {
    const forges = await safeInvoke<Forge[]>('pick_folder_forge', { intent });
    if (forges.length === 0) return forges;
    const activeLocation = folderLocationOf(get().active ?? getActiveForgeName());
    if (intent.action === 'replace') {
      // The open Forge's folder was closed to take the new access: rebind everything.
      if (intent.location === activeLocation) await runForgeTransition(async () => undefined);
      else await get().loadForges();
      return forges;
    }
    if (forges.length === 1) {
      await get().switchTo(forges[0].id ?? forges[0].name);
      return forges;
    }
    await get().loadForges();
    return forges;
  },

  forgetFolderForge: async (location) => {
    await safeInvoke<void>('forget_folder_forge', { location });
    await get().loadForges();
  },
}));
