import assert from 'node:assert/strict';
import path from 'node:path';

import {
  forgeDir,
  forgeNotes,
  note,
  readIfExists,
  shot,
  waitForDisk,
  waitForToast,
  writeLikeSyncClient,
} from '../lib/app.mjs';
import { createNote, editorText, ensureReady, typeInEditor } from '../lib/ui.mjs';

const conflictDialog = '//*[@aria-labelledby="confirm-dialog-title"]';

describe('5. A sync client rewrites the open note', () => {
  let forge;
  let file;

  before(async () => {
    await ensureReady();
    forge = await forgeDir();
    file = path.join(forge, 'notes', 'Synced.md');
    await createNote('Synced');
    await typeInEditor('original line');
    await waitForDisk(() => readIfExists(file)?.includes('original line'), 'The note never saved');
    await browser.pause(1000);
  });

  it('updates a clean open note in place and says so', async () => {
    writeLikeSyncClient(file, 'changed on another device\n');
    // A local Forge says "updated on disk"; only an iCloud Forge says "another device".
    const toast = await waitForToast(/updated on disk|Updated from another device/i);
    note('clean-reload-toast', toast);
    await browser.waitUntil(
      async () => (await editorText()).includes('changed on another device'),
      {
        timeoutMsg: 'The open note did not pick up the outside change',
      }
    );
    assert.ok(!(await editorText()).includes('original line'));
    await shot('05-clean-update');
  });

  it('never loses text when the user has unsaved edits too', async () => {
    await typeInEditor(' plus my unsaved words');
    writeLikeSyncClient(file, 'second outside version\n');
    // Keep typing faster than the 300 ms autosave so the edit is still unsaved
    // when the watcher reports the outside write, as when a sync lands mid-sentence.
    const dialog = await $(conflictDialog);
    for (let i = 0; i < 60 && !(await dialog.isDisplayed()); i++) {
      await browser.keys(i % 2 ? 'y' : 'x');
      await browser.pause(120);
    }
    const dialogShown = await dialog.isDisplayed();
    note('conflict-dialog-shown', dialogShown);
    assert.ok(dialogShown, 'No conflict dialog while the note had unsaved edits');
    await shot('05-conflict-dialog');
    assert.match(await dialog.getText(), /This note changed on disk\./);
    await $(`${conflictDialog}//button[normalize-space()="Use disk version"]`).click();
    await waitForToast(/Saved your version as/);
    await browser.pause(2000);
    const all = Object.values(forgeNotes(forge)).join('\n---\n');
    note(
      'notes-after-conflict',
      Object.fromEntries(
        Object.entries(forgeNotes(forge)).filter(([rel]) => rel.includes('Synced'))
      )
    );
    assert.ok(all.includes('plus my unsaved words'), 'The unsaved edit was lost');
    assert.ok(all.includes('second outside version'), 'The outside version was lost');
    assert.equal(readIfExists(file), 'second outside version\n', 'Use disk version kept mine');
    await browser.waitUntil(async () => (await editorText()).includes('second outside version'), {
      timeoutMsg: 'The editor does not show the disk version',
    });
    await shot('05-after-conflict');
  });
});
