import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import { forgeDir, invoke, note, recordTiming, shot } from '../lib/app.mjs';
import { editorText, ensureReady, openIndex, openNote, waitForNoteCard } from '../lib/ui.mjs';

const COUNT = 2000;

function generateForge(root) {
  for (const sub of ['notes', 'daily', 'weekly', 'templates', '.trash']) {
    fs.mkdirSync(path.join(root, sub), { recursive: true });
  }
  for (let i = 0; i < COUNT; i++) {
    const folder = `Area ${i % 20}`;
    const name = `Note ${String(i).padStart(4, '0')}`;
    const links = [1, 7, 31].map(
      (step) => `[[Note ${String((i + step) % COUNT).padStart(4, '0')}]]`
    );
    fs.mkdirSync(path.join(root, 'notes', folder), { recursive: true });
    fs.writeFileSync(
      path.join(root, 'notes', folder, `${name}.md`),
      `# ${name}\n\nBody of note ${i} with links ${links.join(' ')}.\n\n- [ ] task ${i}\n`
    );
  }
}

describe('10. A Forge with 2,000 notes', () => {
  let root;

  before(async () => {
    await ensureReady();
    root = path.join(path.dirname(await forgeDir()), 'Large');
    const started = Date.now();
    generateForge(root);
    recordTiming('generate-2000-notes', Date.now() - started);
    await invoke('set_active_forge', { name: 'Large' });
  });

  it('starts to an interactive sidebar in reasonable time', async () => {
    const started = Date.now();
    await browser.reloadSession();
    await ensureReady();
    const shell = Date.now() - started;
    const indexStarted = Date.now();
    await openIndex();
    recordTiming('large-forge-open-index', Date.now() - indexStarted);
    await browser.waitUntil(async () => (await $$('.folder-label')).length >= 20, {
      timeout: 120000,
      timeoutMsg: 'The Index never listed the 20 folders',
    });
    const listed = Date.now() - started;
    recordTiming('large-forge-start-to-shell', shell);
    recordTiming('large-forge-start-to-folders-listed', listed);
    await shot('10-large-forge');
    assert.ok(listed < 60000, `Startup took ${listed} ms`);
  });

  it('lists every note through the backend', async () => {
    const started = Date.now();
    const notes = await invoke('list_notes');
    recordTiming('list-notes-2000', Date.now() - started);
    const standalone = notes.filter((n) => !n.isDaily && !n.isWeekly);
    note('list-notes-count', standalone.length);
    assert.ok(standalone.length >= COUNT, `list_notes returned ${standalone.length}`);
  });

  it('opens a note from the sidebar and responds to scrolling', async () => {
    await openIndex();
    const folder = await $(
      '//*[@role="region"][@aria-label="Index"]//*[@role="button"][@aria-expanded][.//span[contains(@class,"folder-label")][normalize-space()="Area 3"]]'
    );
    await folder.waitForExist({ timeoutMsg: 'No Area 3 folder in the Index' });
    if ((await folder.getAttribute('aria-expanded')) !== 'true') {
      await browser.execute((row) => row.click(), folder);
    }
    let started = Date.now();
    await waitForNoteCard('Note 0003', 30000);
    recordTiming('find-note-card', Date.now() - started);
    started = Date.now();
    await openNote('Note 0003');
    await browser.waitUntil(async () => (await editorText()).includes('Body of note 3'), {
      timeoutMsg: 'The note did not open',
    });
    recordTiming('open-note-from-sidebar', Date.now() - started);
    await openIndex();
    await waitForNoteCard('Note 0003');
    const frame = await browser.execute(
      () =>
        new Promise((resolve) => {
          const list =
            document.querySelector('.note-card')?.closest('[class*="overflow"]') ??
            document.scrollingElement;
          const begin = performance.now();
          let frames = 0;
          const step = () => {
            list.scrollTop += 400;
            frames += 1;
            if (frames < 30) requestAnimationFrame(step);
            else resolve({ ms: performance.now() - begin, frames });
          };
          requestAnimationFrame(step);
        })
    );
    recordTiming('sidebar-scroll-30-frames', frame.ms, { frames: frame.frames });
    note('sidebar-card-count', (await $$('.note-card')).length);
    await shot('10-large-forge-open');
  });
});
