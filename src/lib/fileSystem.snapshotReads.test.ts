/** Reads that are not the editor's must leave the note's save-conflict baseline alone. */

import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { NoteFile } from '@/types';

const invokeMock = vi.fn();

vi.mock('./ipc', () => ({
  safeInvoke: (...args: unknown[]) => invokeMock(...(args as [string, unknown])),
}));

import {
  exportNoteAsPlaintext,
  readNoteWithMeta,
  renameTagGlobally,
  writeNote,
} from './fileSystem';
import { exportMobileNote } from './mobileNoteExport';
import { dispatchPluginCall } from './plugins/api';

const file = (name: string): NoteFile => ({
  name,
  path: `notes/${name}`,
  isDaily: false,
  isWeekly: false,
  isLocked: false,
});

let disk: Record<string, string>;

beforeEach(() => {
  invokeMock.mockReset();
  disk = { 'A.md': 'original', 'B.md': 'tagged #old' };
  invokeMock.mockImplementation(async (command: string, args: Record<string, unknown>) => {
    if (command === 'list_notes') return Object.keys(disk).map(file);
    if (command === 'read_note') {
      const content = disk[args.filename as string] ?? '';
      return { content, color: null, contentHash: `hash:${content}` };
    }
    if (command === 'write_note') {
      disk[args.filename as string] = args.content as string;
      return { contentHash: `hash:${args.content}`, conflictCopy: null };
    }
    return true;
  });
});

function lastWrite(filename: string) {
  const call = [...invokeMock.mock.calls]
    .reverse()
    .find(([command, args]) => command === 'write_note' && args.filename === filename);
  return call?.[1] as Record<string, unknown> | undefined;
}

describe('a background read of a note the editor has open', () => {
  it.each([
    [
      'a plugin notes.read',
      () => dispatchPluginCall('demo', ['notes.read'], 'notes.read', ['notes/A.md']),
    ],
    ['an unrelated tag rename', () => renameTagGlobally('old', 'new')],
    ['a plaintext export', () => exportNoteAsPlaintext('A.md', '/tmp/A.txt', false, false)],
    ['a mobile plaintext export', () => exportMobileNote('notes/A.md', 'plaintext')],
  ])('keeps the conflict copy for %s', async (_label, read) => {
    await readNoteWithMeta('A.md', false, false);
    disk['A.md'] = 'synced elsewhere';

    await read();
    await writeNote('A.md', 'mine', false, false);

    expect(lastWrite('A.md')?.baseHash).toBe('hash:original');
  });
});

describe('a tag rename', () => {
  it('writes against the body it read and leaves the editor baseline behind', async () => {
    await readNoteWithMeta('B.md', false, false);

    await renameTagGlobally('old', 'new');
    expect(lastWrite('B.md')).toMatchObject({
      content: 'tagged #new',
      baseHash: 'hash:tagged #old',
    });

    await writeNote('B.md', 'tagged #old more', false, false);
    expect(lastWrite('B.md')?.baseHash).toBe('hash:tagged #old');
  });

  it('reports the notes it rewrote', async () => {
    await expect(renameTagGlobally('old', 'new')).resolves.toEqual({
      count: 1,
      paths: ['notes/B.md'],
    });
  });
});
