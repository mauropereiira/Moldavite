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

const PRESETS = [
  ['default', 'Cream'],
  ['sage', 'Sage'],
  ['slate', 'Slate'],
  ['clay', 'Clay'],
  ['plum', 'Plum'],
  ['graphite', 'Graphite'],
  ['autumn', 'Autumn'],
  ['winter', 'Winter'],
];

async function pickMode(mode) {
  const option = await $(
    `//*[@role="radiogroup"][@aria-label="Theme"]//*[@role="radio"][normalize-space()=${xq(mode)}]`
  );
  await option.click();
}

describe('7. Every theme preset, light and dark', () => {
  before(async () => {
    await ensureReady();
    await createNote('Theme sample');
    await typeInEditor('Heading text and a paragraph to see each theme with.');
  });

  for (const mode of ['Light', 'Dark']) {
    for (const [id, label] of PRESETS) {
      it(`${label} in ${mode}`, async () => {
        await openSettings('Appearance');
        await pickMode(mode);
        const preset = await $(
          `//*[@role="radiogroup"][@aria-label="Colour preset"]//button[@role="radio"][contains(normalize-space(), ${xq(label)})]`
        );
        await preset.waitForClickable({ timeoutMsg: `No ${label} preset` });
        await preset.click();
        await browser.pause(300);
        const state = await rootState();
        note(`theme-${id}-${mode}`, state);
        assert.equal(state.theme, id);
        assert.equal(state.dark, mode === 'Dark');
        assert.equal(await preset.getAttribute('aria-checked'), 'true');
        await shot(`07-${mode.toLowerCase()}-${id}-settings`);
        await closeSettings();
        await shot(`07-${mode.toLowerCase()}-${id}-editor`);
      });
    }
  }
});
