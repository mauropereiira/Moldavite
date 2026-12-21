import assert from 'node:assert/strict';
import path from 'node:path';

import {
  forgeDir,
  isInside,
  isWindows,
  note,
  readIfExists,
  recordTiming,
  shot,
  waitForDisk,
} from '../lib/app.mjs';
import {
  createNote,
  driverTypingProbe,
  editorText,
  ensureReady,
  openNote,
  typeInEditor,
} from '../lib/ui.mjs';

describe('1. First launch, first note, restart', () => {
  let forge;

  it('starts on a fresh profile and finishes onboarding', async () => {
    const started = Date.now();
    const steps = await ensureReady({ screenshots: true });
    recordTiming('first-launch-to-shell', Date.now() - started);
    note('onboarding-steps', steps);
    assert.ok(steps.length > 0, 'A fresh profile shows onboarding');
    forge = await forgeDir();
    note('forge', forge);
    assert.ok(
      isInside(forge, process.env.MOLDAVITE_E2E_BASE),
      `Forge ${forge} is in the temp folder`
    );
    await shot('01-after-onboarding');
  });

  it('creates a note, types, and autosaves it to disk', async () => {
    note('driver-typing-probe', await driverTypingProbe('Hello, aabb'));
    await createNote('First note');
    await typeInEditor('Hello from the end-to-end suite');
    const file = path.join(forge, 'notes', 'First note.md');
    await waitForDisk(
      () => readIfExists(file)?.includes('Hello from the end-to-end suite'),
      `${file} never got the typed text`
    );
    await shot('01-first-note');
  });

  it('shows the note again after the app restarts', async () => {
    const started = Date.now();
    await browser.reloadSession();
    const steps = await ensureReady();
    recordTiming('restart-to-shell', Date.now() - started);
    // msedgedriver gives every session a fresh WebView2 user data folder, so
    // localStorage, where onboarding is remembered, only survives on Linux.
    if (isWindows) note('onboarding-after-restart', steps);
    else assert.deepEqual(steps, [], 'Onboarding does not come back after a restart');
    await openNote('First note');
    await browser.waitUntil(
      async () => (await editorText()).includes('Hello from the end-to-end suite'),
      { timeoutMsg: 'The reopened note lost its text' }
    );
    await shot('01-after-restart');
  });
});
