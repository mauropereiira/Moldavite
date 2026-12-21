import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import { listFiles, waitForToast } from './app.mjs';
import { clickButton, noteMenu, setInput } from './ui.mjs';

export const PASSWORD = 'Correct-Horse-42!';
export const passwordDialog = '//div[@role="dialog"][@aria-labelledby="password-modal-title"]';

/** No file anywhere in the Forge, hidden ones included, holds the secret. */
export function assertNoPlaintext(forge, secret) {
  const leaks = listFiles(forge).filter((rel) =>
    fs.readFileSync(path.join(forge, rel)).includes(Buffer.from(secret))
  );
  assert.deepEqual(leaks, [], `Plaintext found in ${leaks.join(', ')}`);
}

export async function lockNote(title, password = PASSWORD) {
  await noteMenu(title, 'Lock note');
  await setInput('#password', password);
  await setInput('#confirmPassword', password);
  await clickButton('Lock note', passwordDialog);
  await waitForToast(/Note locked/);
}
