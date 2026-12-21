import { open } from '@tauri-apps/plugin-dialog';
import { safeInvoke } from '../ipc';
import { isMobilePlatform } from '../platform';
import { settleOwedWritesFor } from '../autosaveFlush';

export interface Counts {
  dailyNotes: number;
  weeklyNotes: number;
  standaloneNotes: number;
  images: number;
  templates: number;
  skipped: number;
  warning?: string;
  bytes: number;
}

export interface Preview {
  counts: Counts;
  newName: string;
  currentName: string;
  conflicts: number;
  currentNotes: number;
  currentImages: number;
  selection: boolean;
  canReplace: boolean;
  legacy: boolean;
  fingerprint: string;
}

export type Destination = 'new' | 'merge' | 'replace';
export interface Source {
  path: string;
  password?: string;
}

export function pickDocument(title: string, extension: string) {
  return open({
    title,
    ...(isMobilePlatform() ? {} : { filters: [{ name: title, extensions: [extension] }] }),
  });
}

function transfer<T>(
  { path, password }: Source,
  mode: Destination | 'preview',
  expected?: Preview
) {
  const options = { merge: mode === 'merge', transfer: { mode, expected } };
  return password === undefined
    ? safeInvoke<T>('import_notes', { zipPath: path, ...options })
    : safeInvoke<T>('import_encrypted_backup', { backupPath: path, password, ...options });
}

export function previewForge(source: Source) {
  return transfer<Preview>(source, 'preview');
}

export async function importForge(source: Source, mode: Destination, expected: Preview) {
  await settleOwedWritesFor('Import');
  return transfer<Counts>(source, mode, expected);
}

export function summary(counts: Counts) {
  const { standaloneNotes, dailyNotes, weeklyNotes, images, templates, bytes } = counts;
  return `${standaloneNotes} notes, ${dailyNotes} daily, ${weeklyNotes} weekly, ${images} images, ${templates} templates · ${bytes.toLocaleString()} bytes`;
}
