import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import {
  forgeDir,
  forgeNotes,
  invoke,
  note,
  shot,
  waitForDisk,
  waitForToast,
  writeLikeSyncClient,
} from '../lib/app.mjs';
import {
  answerNextDialog,
  dialogReport,
  clickButton,
  closeSettings,
  ensureReady,
  openSettings,
  waitForNoteCard,
} from '../lib/ui.mjs';

const importDialog = '//div[@role="dialog"][@aria-labelledby="settings-data-import-title"]';

async function importArchive(zip, destination) {
  await openSettings('Data');
  await answerNextDialog(zip);
  await clickButton('Import Forge');
  const choice = await $(
    `${importDialog}//label[starts-with(normalize-space(), ${JSON.stringify(destination)})]`
  );
  await choice.waitForClickable({ timeoutMsg: `No "${destination}" choice in the import preview` });
  await shot(`04-preview-${destination.split(' ')[0].toLowerCase()}`);
  await choice.click();
  if (destination.startsWith('Replace')) {
    await clickButton('Review replacement', importDialog);
    await clickButton('Replace all');
  } else {
    await clickButton('Import', importDialog);
  }
  const done = await $(
    '//*[normalize-space()="Import complete"][not(*[normalize-space()="Import complete"])]'
  );
  await done.waitForDisplayed({ timeout: 60000, timeoutMsg: 'Import never completed' });
  await shot(`04-done-${destination.split(' ')[0].toLowerCase()}`);
}

async function switchForge(name) {
  await invoke('set_active_forge', { name });
  await browser.execute(() => window.location.reload());
  await ensureReady();
}

describe('4. Export a Forge, import it as New, Merge and Replace', () => {
  let source;
  let forgesRoot;
  let zip;
  let expected;

  before(async () => {
    await ensureReady();
    source = await forgeDir();
    forgesRoot = path.dirname(source);
    writeLikeSyncClient(path.join(source, 'notes', 'Export one.md'), 'First exported note\n');
    writeLikeSyncClient(
      path.join(source, 'notes', 'Projects', 'Plan.md'),
      '# Plan\n\n- [ ] ship\n'
    );
    writeLikeSyncClient(path.join(source, 'daily', '2026-01-02.md'), 'A daily entry\n');
    await waitForNoteCard('Export one');
    expected = forgeNotes(source);
  });

  it('exports the Forge archive from Settings', async () => {
    zip = path.join(process.env.MOLDAVITE_E2E_BASE, 'export', 'forge.zip');
    fs.mkdirSync(path.dirname(zip), { recursive: true });
    await openSettings('Data');
    await answerNextDialog(zip);
    await clickButton('Export Forge');
    await browser.pause(1500);
    await dialogReport();
    await waitForToast(/Notes exported successfully/, 60000);
    await waitForDisk(() => fs.existsSync(zip) && fs.statSync(zip).size > 0, 'No archive on disk');
    note('archive-bytes', fs.statSync(zip).size);
    await closeSettings();
  });

  it('imports it as a new Forge with identical notes', async () => {
    const before = new Set(fs.readdirSync(forgesRoot));
    await importArchive(zip, 'New Forge');
    const created = fs.readdirSync(forgesRoot).filter((name) => !before.has(name));
    assert.equal(created.length, 1, `Expected one new Forge, got ${created.join(', ')}`);
    assert.deepEqual(forgeNotes(path.join(forgesRoot, created[0])), expected);
    await clickButton('Stay in Default');
  });

  it('merges it into a second Forge and keeps that Forge’s own notes', async () => {
    await invoke('create_forge', { name: 'Second' });
    const second = path.join(forgesRoot, 'Second');
    writeLikeSyncClient(path.join(second, 'notes', 'Only in second.md'), 'Mine alone\n');
    writeLikeSyncClient(path.join(second, 'notes', 'Export one.md'), 'A different version\n');
    await switchForge('Second');
    await waitForNoteCard('Only in second');
    await importArchive(zip, 'Merge into');
    const merged = forgeNotes(second);
    note('merge-result', Object.keys(merged));
    assert.equal(merged['notes/Only in second.md'], 'Mine alone\n');
    for (const [rel, text] of Object.entries(expected)) {
      if (rel === 'notes/Export one.md') continue;
      assert.equal(merged[rel], text, `${rel} after Merge`);
    }
    // Merge skips files that already exist, so the clashing note keeps this Forge's version.
    assert.equal(merged['notes/Export one.md'], 'A different version\n');
    const stay = await $(
      '//button[starts-with(normalize-space(),"Stay in") or normalize-space()="Reload Forge"]'
    );
    if (await stay.isExisting()) await stay.click();
  });

  it('replaces the second Forge with the archive', async () => {
    const second = path.join(forgesRoot, 'Second');
    await importArchive(zip, 'Replace in');
    assert.deepEqual(forgeNotes(second), expected);
    await shot('04-after-replace');
  });
});
