import assert from 'node:assert/strict';

import { note, shot } from '../lib/app.mjs';
import {
  closeSettings,
  createNote,
  ensureReady,
  openSettings,
  rootState,
  typeInEditor,
  xq,
} from '../lib/ui.mjs';

const SPACING = [
  ['Tight', 1.3],
  ['Compact', 1.4],
  ['Normal', 1.75],
  ['Relaxed', 2],
];

async function paragraphLineHeight() {
  return browser.execute(() => {
    const p = document.querySelector('div.ProseMirror p');
    if (!p) return null;
    const style = getComputedStyle(p);
    return parseFloat(style.lineHeight) / parseFloat(style.fontSize);
  });
}

describe('8. Line spacing and Compact mode', () => {
  before(async () => {
    await ensureReady();
    await createNote('Spacing sample');
    await typeInEditor(
      'A paragraph long enough to wrap across more than one line so the spacing between lines is visible in the screenshot of every step.'
    );
  });

  for (const [label, value] of SPACING) {
    it(`applies ${label} line spacing to the editor`, async () => {
      await openSettings('Appearance');
      const option = await $(
        `//*[@role="radiogroup"][@aria-label="Line spacing"]//*[@role="radio"][normalize-space()=${xq(label)}]`
      );
      await option.scrollIntoView();
      await option.click();
      await closeSettings();
      const state = await rootState();
      const ratio = await paragraphLineHeight();
      note(`spacing-${label}`, { variable: state.lineHeight, ratio });
      assert.equal(Number(state.lineHeight), value);
      assert.ok(
        ratio && Math.abs(ratio - value) < 0.06,
        `Paragraph line height ${ratio} is not ${value}`
      );
      await shot(`08-spacing-${label.toLowerCase()}`);
    });
  }

  it('turns Compact mode on and off', async () => {
    await openSettings('Appearance');
    const toggle = await $('button[role="switch"][aria-label="Compact mode"]');
    await toggle.scrollIntoView();
    const wasOn = (await toggle.getAttribute('aria-checked')) === 'true';
    await toggle.click();
    await browser.waitUntil(async () => (await rootState()).compact === !wasOn, {
      timeoutMsg: 'Compact mode class did not change',
    });
    assert.equal(await toggle.getAttribute('aria-checked'), String(!wasOn));
    await closeSettings();
    await shot('08-compact-on');
    await openSettings('Appearance');
    await $('button[role="switch"][aria-label="Compact mode"]').click();
    await browser.waitUntil(async () => (await rootState()).compact === wasOn, {
      timeoutMsg: 'Compact mode did not turn back',
    });
    await closeSettings();
  });
});
