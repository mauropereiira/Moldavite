import { open } from '../nativeDialog';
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
  /** Files outside images/ that aren't Markdown notes. */
  otherFiles: number;
  fingerprint: string;
}

export type Destination = 'new' | 'merge' | 'replace';
export interface Source {
  path: string;
  password?: string;
  /** The archive just received over Wi-Fi; the backend holds its path. */
  received?: boolean;
}

export function pickDocument(title: string, extension: string) {
  return open({
    title,
    ...(isMobilePlatform() ? {} : { filters: [{ name: title, extensions: [extension] }] }),
  });
}

function transfer<T>(
  { path, password, received }: Source,
  mode: Destination | 'preview',
  expected?: Preview
) {
  const options = { merge: mode === 'merge', transfer: { mode, expected } };
  if (received) return safeInvoke<T>('wifi_import_received', { transfer: options.transfer });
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

export function plural(count: number, one: string, many = `${one}s`) {
  return `${count.toLocaleString()} ${count === 1 ? one : many}`;
}

export function summary(counts: Counts) {
  const parts = [
    [counts.standaloneNotes, 'note'],
    [counts.dailyNotes, 'daily note'],
    [counts.weeklyNotes, 'weekly note'],
    [counts.images, 'image'],
    [counts.templates, 'template'],
  ] as const;
  const shown = parts.filter(([count]) => count > 0).map(([count, one]) => plural(count, one));
  if (shown.length === 0) return 'Nothing to import';
  return `${shown.join(', ')} · ${plural(counts.bytes, 'byte')}`;
}
