import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import {
  forgeDir,
  forgeNotes,
  invoke,
  readIfExists,
  shot,
  waitForDisk,
  waitForToast,
} from '../lib/app.mjs';
import { PASSWORD, assertNoPlaintext, lockNote, passwordDialog } from '../lib/flows.mjs';
import {
  clickButton,
  createNote,
  dialog,
  editorText,
  ensureReady,
  noteMenu,
  openNote,
  setInput,
  typeInEditor,
  waitForNoteCard,
} from '../lib/ui.mjs';

const names = (dir) => fs.readdirSync(dir).map((name) => name.normalize('NFC'));

describe('9. Accented and CJK names', () => {
  let forge;
  const at = (rel) => path.join(forge, 'notes', rel);

  before(async () => {
    await ensureReady();
    forge = await forgeDir();
  });

  it('creates Café and 日本語 with Unicode content', async () => {
    await createNote('Café');
    await typeInEditor('Crème brûlée ü ñ');
    await createNote('日本語');
    await typeInEditor('こんにちは世界');
    await waitForDisk(
      () => readIfExists(at('Café.md'))?.includes('Crème brûlée'),
      `Café.md: ${names(path.join(forge, 'notes'))}`
    );
    await waitForDisk(
      () => readIfExists(at('日本語.md'))?.includes('こんにちは世界'),
      `日本語.md: ${names(path.join(forge, 'notes'))}`
    );
    await shot('09-created');
  });

  it('renames Café to Café crème', async () => {
    await noteMenu('Café', 'Rename…');
    await setInput('#rename-note-input', 'Café crème');
    await clickButton('Rename', dialog);
    await waitForNoteCard('Café crème');
    await waitForDisk(() => fs.existsSync(at('Café crème.md')), 'Rename did not land on disk');
    assert.ok(!names(path.join(forge, 'notes')).includes('Café.md'));
  });

  it('locks and unlocks 日本語', async () => {
    await lockNote('日本語');
    await waitForDisk(() => fs.existsSync(at('日本語.md.locked')), 'No locked file for 日本語');
    assertNoPlaintext(forge, 'こんにちは世界');
    await noteMenu('日本語', 'Remove lock');
    await setInput('#password', PASSWORD);
    await clickButton('Remove lock', passwordDialog);
    await waitForToast(/permanently unlocked/);
    await waitForDisk(
      () => readIfExists(at('日本語.md'))?.includes('こんにちは世界'),
      'Unlock lost the text'
    );
    await openNote('日本語');
    await browser.waitUntil(async () => (await editorText()).includes('こんにちは世界'));
  });

  it('round-trips both names through export and import', async () => {
    const zip = path.join(process.env.MOLDAVITE_E2E_BASE, 'export', 'unicode.zip');
    fs.mkdirSync(path.dirname(zip), { recursive: true });
    await invoke('export_notes', { destination: zip });
    const preview = await invoke('import_notes', {
      zipPath: zip,
      merge: false,
      transfer: { mode: 'preview' },
    });
    await invoke('import_notes', {
      zipPath: zip,
      merge: false,
      transfer: { mode: 'new', expected: preview },
    });
    const imported = path.join(path.dirname(forge), preview.newName);
    const notes = forgeNotes(imported);
    assert.equal(
      notes['notes/Café crème.md']?.includes('Crème brûlée'),
      true,
      Object.keys(notes).join(', ')
    );
    assert.equal(
      notes['notes/日本語.md']?.includes('こんにちは世界'),
      true,
      Object.keys(notes).join(', ')
    );
  });
});
