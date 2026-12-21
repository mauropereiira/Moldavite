/**
 * Frontend cache and mutations for note colors stored in YAML frontmatter.
 * Keys use the same daily/standalone note addresses as backend color commands;
 * successful mutations update the cache only after persistence succeeds.
 * Reads finish after the local edits they raced: a color chosen, renamed or
 * refreshed after a read started (or still being saved) wins over what that
 * read found. Full scans run one at a time; overlapping requests fold into one
 * more scan.
 */

import { create } from 'zustand';
import { getAllNoteColors, setNoteColor } from '@/lib';
import { safeInvoke } from '@/lib/ipc';
import type { NoteColorId } from '@/components/ui/NoteColorPicker';

interface NoteColorsState {
  colors: Record<string, string>;
  isLoading: boolean;
  loadColors: () => Promise<void>;
  /** Re-read the colors of these notes only, after they changed outside the app. */
  refreshColors: (paths: string[]) => Promise<void>;
  getColor: (notePath: string) => NoteColorId;
  setColor: (notePath: string, colorId: NoteColorId) => Promise<void>;
  renameColor: (oldPath: string, newPath: string) => void;
}

/** Must not exceed `MAX_PATHS` in `note_colors.rs`. */
const BATCH = 200;
const FULL_SCAN_ABOVE = 1000;

let sequence = 0;
const changedAt = new Map<string, number>();
const saving = new Map<string, number>();
let scan: Promise<void> | null = null;
let rescanRequested = false;

function endSave(path: string): void {
  const count = (saving.get(path) ?? 1) - 1;
  if (count > 0) saving.set(path, count);
  else saving.delete(path);
}

function touch(...paths: string[]): void {
  sequence += 1;
  for (const path of paths) changedAt.set(path, sequence);
}

export const useNoteColorsStore = create<NoteColorsState>((set, get) => {
  const merge = (fresh: Record<string, string | null>, startedAt: number, full: boolean) => {
    set((state) => {
      const colors: Record<string, string> = full ? {} : { ...state.colors };
      for (const [path, color] of Object.entries(fresh)) {
        if (color) colors[path] = color;
        else delete colors[path];
      }
      const newer = [...changedAt]
        .filter(([, at]) => at > startedAt)
        .map(([path]) => path)
        .concat([...saving.keys()]);
      for (const path of newer) {
        const current = state.colors[path];
        if (current) colors[path] = current;
        else delete colors[path];
      }
      return { colors, isLoading: false };
    });
  };

  const scanUntilSettled = async () => {
    do {
      rescanRequested = false;
      const startedAt = sequence;
      try {
        merge(await getAllNoteColors(), startedAt, true);
      } catch (error) {
        console.error('[noteColorsStore] Failed to load colors:', error);
        set({ isLoading: false });
      }
    } while (rescanRequested);
  };

  return {
    colors: {},
    isLoading: true,

    loadColors: () => {
      if (scan) {
        rescanRequested = true;
        return scan;
      }
      scan = scanUntilSettled().finally(() => {
        scan = null;
      });
      return scan;
    },

    refreshColors: async (paths: string[]) => {
      if (paths.length > FULL_SCAN_ABOVE) return get().loadColors();
      for (let start = 0; start < paths.length; start += BATCH) {
        const startedAt = sequence;
        try {
          const fresh = await safeInvoke<Record<string, string | null>>('get_note_colors', {
            paths: paths.slice(start, start + BATCH),
          });
          merge(fresh, startedAt, false);
          touch(...Object.keys(fresh));
        } catch (error) {
          console.error('[noteColorsStore] Failed to refresh colors:', error);
        }
      }
    },

    getColor: (notePath: string): NoteColorId => {
      return (get().colors[notePath] as NoteColorId) || 'default';
    },

    setColor: async (notePath: string, colorId: NoteColorId) => {
      touch(notePath);
      saving.set(notePath, (saving.get(notePath) ?? 0) + 1);
      try {
        // Optimistic update - update state immediately for responsiveness
        if (colorId === 'default') {
          const { [notePath]: _, ...rest } = get().colors;
          set({ colors: rest });
        } else {
          set({ colors: { ...get().colors, [notePath]: colorId } });
        }

        await setNoteColor(notePath, colorId === 'default' ? null : colorId);
        touch(notePath);
      } catch (error) {
        console.error('[noteColorsStore] Failed to set color:', error);
        // Revert on error by reloading
        touch();
        endSave(notePath);
        await get().loadColors();
        return;
      }
      endSave(notePath);
    },

    renameColor: (oldPath: string, newPath: string) => {
      const colors = get().colors;
      if (!(oldPath in colors)) return;
      touch(oldPath, newPath);
      const { [oldPath]: color, ...rest } = colors;
      set({ colors: { ...rest, [newPath]: color } });
    },
  };
});
