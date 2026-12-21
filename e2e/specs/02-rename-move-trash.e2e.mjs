import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import {
  forgeDir,
  listFiles,
  note,
  readIfExists,
  shot,
  waitForDisk,
  waitForToast,
  writeLikeSyncClient,
} from '../lib/app.mjs';
import {
  clickButton,
  dialog,
  ensureReady,
  noteMenu,
  openIndex,
  setInput,
  waitForNoteCard,
} from '../lib/ui.mjs';

describe('2. Rename with inbound links, move to a folder, trash and restore', () => {
  let forge;
  const at = (rel) => path.join(forge, 'notes', rel);

  before(async () => {
    await ensureReady();
    forge = await forgeDir();
    writeLikeSyncClient(at('Target.md'), 'The target body\n');
    writeLikeSyncClient(at('Linker.md'), 'See [[Target]] for details.\n');
    await waitForNoteCard('Target');
    await waitForNoteCard('Linker');
  });

  it('renames a note and rewrites the link to it on disk', async () => {
    await noteMenu('Target', 'Rename…');
    await setInput('#rename-note-input', 'Renamed Target');
    await clickButton('Rename', dialog);
    await waitForNoteCard('Renamed Target');
    await waitForDisk(
      () => fs.existsSync(at('Renamed Target.md')),
      'The renamed file never appeared'
    );
    assert.equal(fs.existsSync(at('Target.md')), false, 'The old name is gone');
    await waitForDisk(
      () => readIfExists(at('Linker.md'))?.includes('[[Renamed Target]]'),
      `The inbound link was not rewritten: ${readIfExists(at('Linker.md'))}`
    );
    assert.equal(readIfExists(at('Renamed Target.md')), 'The target body\n');
    await shot('02-renamed');
    await browser.pause(1000);
    const paint = await browser.execute(() => ({
      reducedMotion: matchMedia('(prefers-reduced-motion: reduce)').matches,
      opacities: [...document.querySelectorAll('.draggable-note-item')].map(
        (row) => getComputedStyle(row).opacity
      ),
    }));
    note('row-paint-after-1s', paint);
    assert.ok(
      paint.opacities.length > 0 && paint.opacities.every((value) => value === '1'),
      `Index rows are not painted: ${JSON.stringify(paint)}`
    );
    await shot('02-renamed-after-1s');
  });

  it('moves the note into a new folder', async () => {
    await openIndex();
    await $('button[title="New folder"]').click();
    await setInput('input[placeholder="Folder name..."]', 'Archive');
    await clickButton('Create', dialog);
    await waitForDisk(() => fs.existsSync(at('Archive')), 'The folder was not created on disk');
    await noteMenu('Renamed Target', 'Move to folder…');
    const row = await $(`${dialog}//*[@role="button"][normalize-space()="Archive"]`);
    await row.waitForClickable();
    await row.click();
    await clickButton('Move', dialog);
    await waitForDisk(
      () => fs.existsSync(at('Archive/Renamed Target.md')),
      `Not moved: ${listFiles(path.join(forge, 'notes')).join(', ')}`
    );
    assert.equal(fs.existsSync(at('Renamed Target.md')), false);
    await shot('02-moved');
  });

  it('deletes a note to the Trash and restores it', async () => {
    await noteMenu('Linker', 'Delete note');
    await clickButton('Delete', dialog);
    await waitForToast(/Note moved to trash/);
    await waitForDisk(() => !fs.existsSync(at('Linker.md')), 'The deleted note is still in place');
    const trashed = listFiles(path.join(forge, '.trash'));
    assert.ok(
      trashed.some((rel) => rel.endsWith('Linker.md')),
      `Linker.md is not in .trash: ${trashed.join(', ')}`
    );
    await $('button[aria-label="Trash"]').click();
    const restore = await $(
      '//*[@role="dialog"][@aria-label="Trash"]//*[normalize-space(text())="Linker"]/ancestor::*[.//button[@aria-label="Restore"]][1]//button[@aria-label="Restore"]'
    );
    await restore.waitForClickable({ timeoutMsg: 'The Trash page has no Restore for Linker' });
    await shot('02-trash');
    await restore.click();
    await waitForToast(/Note restored/);
    await waitForDisk(() => fs.existsSync(at('Linker.md')), 'Restore did not bring the file back');
    assert.match(readIfExists(at('Linker.md')), /\[\[Renamed Target\]\]/);
    await shot('02-restored');
  });
});
