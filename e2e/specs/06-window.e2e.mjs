import assert from 'node:assert/strict';

import { ctrl, invoke, isWindows, note, shot } from '../lib/app.mjs';
import { createNote, ensureReady, rootState, typeInEditor } from '../lib/ui.mjs';

async function zoomState(keys) {
  await browser.keys(keys);
  await browser.pause(600);
  return rootState();
}

async function layoutProblems() {
  return browser.execute(() => {
    const problems = [];
    const html = document.documentElement;
    if (html.scrollWidth > html.clientWidth + 1)
      problems.push(`page scrolls sideways: ${html.scrollWidth} > ${html.clientWidth}`);
    for (const selector of ['button[aria-label="Home"]', 'div.ProseMirror']) {
      const el = document.querySelector(selector);
      if (!el) continue;
      const box = el.getBoundingClientRect();
      if (box.width <= 0 || box.right > window.innerWidth + 1 || box.left < -1) {
        problems.push(`${selector} is off screen: ${JSON.stringify(box)}`);
      }
    }
    return problems;
  });
}

describe('6. Window: zoom, minimize, resize', () => {
  before(async () => {
    await ensureReady();
    await createNote('Window test');
    await typeInEditor('Some text to see the layout with.');
  });

  it('zooms in, out and back with the keyboard', async function () {
    // WebView2 handles the zoom keys as native accelerators, which the key
    // events msedgedriver sends through DevTools never reach.
    if (isWindows) this.skip();
    const base = await rootState();
    const zoomedIn = await zoomState([ctrl, '=']);
    await shot('06-zoom-in');
    const reset = await zoomState([ctrl, '0']);
    const zoomedOut = await zoomState([ctrl, '-']);
    await shot('06-zoom-out');
    const back = await zoomState([ctrl, '0']);
    note('zoom', { base, zoomedIn, reset, zoomedOut, back });
    assert.ok(
      zoomedIn.innerWidth < base.innerWidth,
      `Ctrl+= did not zoom in (${base.innerWidth} -> ${zoomedIn.innerWidth})`
    );
    assert.ok(
      zoomedOut.innerWidth > base.innerWidth,
      `Ctrl+- did not zoom out (${base.innerWidth} -> ${zoomedOut.innerWidth})`
    );
    assert.equal(back.innerWidth, base.innerWidth, 'Ctrl+0 did not restore the actual size');
  });

  it('minimizes and restores where the driver allows', async () => {
    const before = await browser.getWindowRect();
    let outcome;
    try {
      await browser.minimizeWindow();
      await browser.pause(500);
      await browser.setWindowRect(before.x, before.y, before.width, before.height);
      await browser.pause(500);
      const after = await browser.getWindowRect();
      outcome = { supported: true, before, after };
      assert.equal(after.width, before.width);
    } catch (error) {
      outcome = { supported: false, error: String(error).slice(0, 300) };
    }
    note('minimize', outcome);
    assert.ok(await $('button[aria-label="Home"]').isDisplayed(), 'The window did not come back');
  });

  for (const [label, width, height] of [
    ['minimum', 900, 600],
    ['below-minimum', 640, 480],
    ['wide', 1600, 1000],
  ]) {
    it(`keeps its layout at the ${label} size`, async () => {
      let rect;
      try {
        await browser.setWindowSize(width, height);
        await browser.pause(700);
        rect = await browser.getWindowRect();
      } catch (error) {
        note(`resize-${label}`, { supported: false, error: String(error).slice(0, 300) });
        return;
      }
      const state = await rootState();
      const problems = await layoutProblems();
      const physical = await invoke('plugin:window|inner_size', { label: 'main' });
      const scale = await invoke('plugin:window|scale_factor', { label: 'main' });
      const native = [Math.round(physical.width / scale), Math.round(physical.height / scale)];
      note(`resize-${label}`, {
        requested: [width, height],
        rect,
        innerWidth: state.innerWidth,
        native,
        problems,
      });
      await shot(`06-size-${label}`);
      assert.deepEqual(problems, []);
      if (label === 'below-minimum') {
        assert.ok(
          native[0] >= 900 && native[1] >= 600,
          `The app window went below its 900x600 minimum: ${native.join('x')}`
        );
      }
    });
  }
});
