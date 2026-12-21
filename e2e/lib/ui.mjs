import { ctrl, note, shot } from './app.mjs';

export const xq = (text) => {
  if (!text.includes("'")) return `'${text}'`;
  return `concat('${text.split("'").join(`', "'", '`)}')`;
};

export const button = (text, scope = '') => $(`${scope}//button[normalize-space()=${xq(text)}]`);

export const dialog = '//div[@role="dialog" or @role="alertdialog"]';

export async function clickButton(text, scope = '') {
  const el = await button(text, scope);
  await el.waitForClickable({ timeoutMsg: `No clickable button "${text}"` });
  await el.click();
}

/** Finish first-run onboarding if it is showing. Returns the step headings seen. */
export async function completeOnboarding({ screenshots = false } = {}) {
  const backdrop = await $('[data-testid="app-onboarding-backdrop"]');
  const steps = [];
  if (!(await backdrop.isExisting())) return steps;
  const primary = ['Next', 'Continue', 'Keep my theme', 'Get started', 'Done'];
  for (let i = 0; i < 25 && (await backdrop.isExisting()); i++) {
    const heading = await $('#app-onboarding-title');
    const title = (await heading.isExisting()) ? await heading.getText() : '';
    if (!title && i < 10) {
      await browser.pause(500);
      continue;
    }
    steps.push(title || `step-${i}`);
    if (screenshots) await shot(`01-onboarding-${steps.length - 1}`);
    let clicked = false;
    for (const label of primary) {
      const candidate = await $(
        `//*[@data-testid="app-onboarding-backdrop"]//button[normalize-space()=${xq(label)}]`
      );
      if ((await candidate.isExisting()) && (await candidate.isClickable())) {
        await candidate.click();
        clicked = true;
        break;
      }
    }
    if (!clicked) await browser.keys('Escape');
    await browser.pause(400);
  }
  if (await backdrop.isExisting())
    throw new Error(`Onboarding did not finish: ${steps.join(' > ')}`);
  return steps;
}

const homeButton = 'button[aria-label="Home"]';

export async function waitForShell() {
  await browser.waitUntil(
    async () =>
      (await $(homeButton).isExisting()) ||
      (await $('[data-testid="app-onboarding-backdrop"]').isExisting()),
    { timeout: 60000, interval: 250, timeoutMsg: 'The app shell never rendered' }
  );
}

/** Onboarding can open after the shell once a large Forge finishes loading. */
export async function ensureReady(options) {
  await waitForShell();
  const steps = await completeOnboarding(options);
  await $(homeButton).waitForDisplayed({ timeout: 30000 });
  const backdrop = await $('[data-testid="app-onboarding-backdrop"]');
  if (await backdrop.waitForExist({ timeout: 3000 }).catch(() => false)) {
    steps.push(...(await completeOnboarding(options)));
  }
  await dismissToasts();
  return steps;
}

export async function dismissToasts() {
  for (const close of await $$('.toast-container button[aria-label="Dismiss"]')) {
    try {
      await close.click();
    } catch {
      // A toast that timed out between the query and the click is fine.
    }
  }
}

const indexRegion = '[role="region"][aria-label="Index"]';

/** The note list lives in the Index overlay, opened from the icon rail. */
export async function openIndex() {
  const closing = `${indexRegion}.app-overlay-closing`;
  await $(closing).waitForExist({ reverse: true, timeout: 5000 });
  if (await $(indexRegion).isExisting()) return;
  await $('button[aria-label^="Index"]').click();
  await $(indexRegion).waitForDisplayed({ timeoutMsg: 'The Index never opened' });
}

export async function closeIndex() {
  const close = await $('button[aria-label^="Close Index"]');
  if (await close.isExisting()) await close.click();
  await $(indexRegion).waitForExist({ reverse: true, timeout: 10000 });
}

export const noteCard = (title) =>
  $(
    `//div[contains(concat(" ", @class, " "), " note-card ")][.//span[contains(@class,"note-card-title")][normalize-space()=${xq(title)}]]`
  );

export async function waitForNoteCard(title, timeout = 20000) {
  await openIndex();
  const card = await noteCard(title);
  await card.waitForExist({ timeout, timeoutMsg: `The Index never showed "${title}"` });
  return card;
}

export async function editor() {
  const el = await $('div.ProseMirror[contenteditable="true"]');
  await el.waitForDisplayed({ timeout: 20000, timeoutMsg: 'No editable note editor' });
  return el;
}

export async function editorText() {
  const el = await $('div.ProseMirror');
  return (await el.isExisting()) ? el.getText() : '';
}

/** Insert text at the end of the editor the way a keyboard would. */
export async function typeInEditor(text) {
  const el = await editor();
  await browser.execute((node) => node.focus(), el);
  await browser.keys([ctrl, 'End']);
  // WebKitWebDriver drops the second of two identical keys sent back to back.
  for (const [i, part] of text.split(/(?<=(.))(?=\1)/su).entries()) {
    if (i % 2) continue;
    if (i) await browser.pause(60);
    await browser.keys(part);
  }
}

/**
 * Type into a bare input the page did not render, so a dropped key there is
 * the driver's, not the app's.
 */
export async function driverTypingProbe(text) {
  await browser.execute(() => {
    const input = document.createElement('input');
    input.id = 'e2e-typing-probe';
    input.style.cssText = 'position:fixed;top:0;left:0;z-index:99999';
    document.body.append(input);
    input.focus();
  });
  await browser.keys(text);
  return browser.execute(() => {
    const input = document.getElementById('e2e-typing-probe');
    const value = input.value;
    input.remove();
    return value;
  });
}

export async function setInput(selector, value) {
  const input = await $(selector);
  await input.waitForDisplayed({ timeoutMsg: `No input ${selector}` });
  await input.click();
  await browser.keys([ctrl, 'a']);
  await browser.keys('Backspace');
  await input.setValue(value);
  return input;
}

/** Ctrl+N makes an "Untitled" note with its title selected; typing names it. */
export async function createNote(title) {
  if (await $(indexRegion).isExisting()) await closeIndex();
  await browser.keys([ctrl, 'n']);
  const heading = await $('[aria-label="Note title"]');
  await heading.waitForDisplayed({ timeoutMsg: 'Ctrl+N opened no new note' });
  await browser.waitUntil(
    async () =>
      (await heading.getValue()) === 'Untitled' || (await heading.getText()) === 'Untitled',
    {
      timeoutMsg: 'The new note is not Untitled',
    }
  );
  await heading.click();
  await browser.keys([ctrl, 'a']);
  await browser.keys(title);
  await browser.keys('Enter');
  await browser.waitUntil(async () => (await heading.getValue()) === title, {
    timeoutMsg: `The title did not become "${title}"`,
  });
  await editor();
}

export async function openNote(title) {
  const card = await waitForNoteCard(title);
  await card.scrollIntoView();
  await card.click();
}

export async function noteMenu(title, item) {
  const entry = await $(
    `//*[@role="menu"]//button[@role="menuitem"][normalize-space()=${xq(item)}]`
  );
  for (let attempt = 0; attempt < 3 && !(await entry.isExisting()); attempt++) {
    const card = await waitForNoteCard(title);
    await card.scrollIntoView({ block: 'center' });
    const options = await card.$('./following-sibling::button[@aria-label="Note options"]');
    await options.waitForExist({ timeoutMsg: `No options button on "${title}"` });
    await card.moveTo();
    if (await options.isClickable()) await options.click();
    else await browser.execute((button) => button.click(), options);
    await entry.waitForExist({ timeout: 3000 }).catch(() => {});
  }
  await entry.waitForClickable({ timeoutMsg: `No "${item}" in the note menu of "${title}"` });
  await entry.click();
}

export async function openSettings(section) {
  if (await $(indexRegion).isExisting()) await closeIndex();
  if (!(await $('.settings-dialog').isExisting())) {
    await $('button[aria-label^="Settings"]').click();
  }
  await $('.settings-dialog').waitForDisplayed({ timeoutMsg: 'Settings never opened' });
  if (section) {
    const link = await $(
      `//nav[@aria-label="Settings sections"]//button[normalize-space()=${xq(section)}]`
    );
    await link.click();
  }
}

export async function closeSettings() {
  const close = await $('button[aria-label="Close settings"]');
  if (await close.isExisting()) await close.click();
  await $('.settings-dialog').waitForExist({ reverse: true, timeout: 10000 });
}

/**
 * Answer the next native file dialog from inside the page. WebDriver cannot
 * reach the OS picker and Tauri defines `invoke` read-only, so this answers the
 * dialog plugin's IPC request on whichever transport carries it: the custom
 * protocol `fetch`, or the WebKit or WebView2 message handler under the frozen
 * `window.ipc`. Everything after the picker runs through the real UI and backend.
 */
export async function answerNextDialog(path) {
  const installed = await browser.execute((answer) => {
    const isDialog = (cmd) => /^plugin:dialog\|(open|save)$/.test(cmd);
    const state = (window.__e2eDialog = { answer, used: null, seen: [] });
    const originalFetch = window.__e2eOriginalFetch ?? window.fetch;
    window.__e2eOriginalFetch = originalFetch;
    window.fetch = function (input, init) {
      const url = decodeURIComponent(typeof input === 'string' ? input : (input?.url ?? ''));
      const cmd = url.replace(/^[a-z]+:\/\/[^/]+\//, '');
      state.seen.push(`fetch:${cmd}`);
      if (!state.used && isDialog(cmd)) {
        state.used = 'fetch';
        return Promise.resolve(
          new Response(JSON.stringify(state.answer), {
            headers: { 'Tauri-Response': 'ok', 'Content-Type': 'application/json' },
          })
        );
      }
      return originalFetch.call(this, input, init);
    };
    const handler = window.webkit?.messageHandlers?.ipc ?? window.chrome?.webview;
    let patchedHandler = false;
    if (handler && !window.__e2eOriginalPost) {
      const originalPost = handler.postMessage.bind(handler);
      window.__e2eOriginalPost = originalPost;
      try {
        handler.postMessage = function (message) {
          const current = window.__e2eDialog;
          try {
            const parsed = typeof message === 'string' ? JSON.parse(message) : message;
            current?.seen.push(`post:${parsed?.cmd}`);
            if (current && !current.used && isDialog(parsed?.cmd)) {
              current.used = 'postMessage';
              setTimeout(() =>
                window.__TAURI_INTERNALS__.runCallback(parsed.callback, current.answer)
              );
              return;
            }
          } catch {
            // Not a JSON IPC message: pass it through untouched.
          }
          return originalPost(message);
        };
        patchedHandler = handler.postMessage !== originalPost;
      } catch {
        patchedHandler = false;
      }
    }
    return { fetch: true, handler: patchedHandler || Boolean(window.__e2eOriginalPost) };
  }, path);
  note('dialog-stub-installed', installed);
}

/** Which transport answered the last dialog, and the IPC calls seen meanwhile. */
export async function dialogReport() {
  const report = await browser.execute(() => window.__e2eDialog ?? null);
  note('dialog-stub-report', report);
  return report;
}

export async function rootState() {
  return browser.execute(() => {
    const html = document.documentElement;
    const style = getComputedStyle(html);
    return {
      theme: html.dataset.theme ?? null,
      dark: html.classList.contains('dark'),
      compact: html.classList.contains('compact-mode'),
      lineHeight: style.getPropertyValue('--editor-line-height').trim(),
      blockGap: style.getPropertyValue('--editor-block-gap').trim(),
      clientWidth: html.clientWidth,
      scrollWidth: html.scrollWidth,
      innerWidth: window.innerWidth,
      devicePixelRatio: window.devicePixelRatio,
    };
  });
}
