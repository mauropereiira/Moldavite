import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import { forgeDir, readIfExists, shot, waitForDisk, waitForToast } from '../lib/app.mjs';
import { PASSWORD, assertNoPlaintext, lockNote, passwordDialog } from '../lib/flows.mjs';
import {
  clickButton,
  createNote,
  editorText,
  ensureReady,
  noteMenu,
  setInput,
  typeInEditor,
} from '../lib/ui.mjs';

const SECRET = 'plaintext that must never touch the disk';

describe('3. Lock, unlock and wrong password', () => {
  let forge;
  const at = (rel) => path.join(forge, 'notes', rel);

  before(async () => {
    await ensureReady();
    forge = await forgeDir();
    await createNote('Secret');
    await typeInEditor(SECRET);
    await waitForDisk(
      () => readIfExists(at('Secret.md'))?.includes(SECRET),
      'The secret never saved'
    );
  });

  it('locks the note and leaves only ciphertext on disk', async () => {
    await lockNote('Secret');
    await waitForDisk(() => fs.existsSync(at('Secret.md.locked')), 'No .locked file');
    await waitForDisk(() => !fs.existsSync(at('Secret.md')), 'The plaintext file is still there');
    assertNoPlaintext(forge, SECRET);
    await shot('03-locked');
  });

  it('rejects a wrong password with the attempts message', async () => {
    await noteMenu('Secret', 'View note');
    await setInput('#password', 'not-the-password');
    await clickButton('Unlock', passwordDialog);
    const message = await $(
      `${passwordDialog}//*[contains(normalize-space(),"Incorrect password.")][not(*[contains(normalize-space(),"Incorrect password.")])]`
    );
    await message.waitForDisplayed({ timeoutMsg: 'No wrong-password message' });
    assert.match(await message.getText(), /Incorrect password\. \d+ attempts? left/);
    await shot('03-wrong-password');
  });

  it('unlocks for viewing without writing plaintext', async () => {
    await setInput('#password', PASSWORD);
    await clickButton('Unlock', passwordDialog);
    await waitForToast(/Note unlocked/);
    await browser.waitUntil(async () => (await editorText()).includes(SECRET), {
      timeoutMsg: 'The unlocked note does not show its text',
    });
    await shot('03-unlocked-view');
    await browser.pause(1500);
    assertNoPlaintext(forge, SECRET);
    assert.ok(fs.existsSync(at('Secret.md.locked')));
  });

  it('removes the lock and restores the Markdown file', async () => {
    await noteMenu('Secret', 'Remove lock');
    await setInput('#password', PASSWORD);
    await clickButton('Remove lock', passwordDialog);
    await waitForToast(/permanently unlocked/);
    await waitForDisk(
      () => readIfExists(at('Secret.md'))?.includes(SECRET),
      'No plaintext after removing the lock'
    );
    assert.equal(fs.existsSync(at('Secret.md.locked')), false);
  });
});
