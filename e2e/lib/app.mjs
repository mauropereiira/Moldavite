import fs from 'node:fs';
import path from 'node:path';

export const isWindows = process.platform === 'win32';
export const platformName = isWindows ? 'windows' : 'linux';
export const ctrl = 'Control';

const artifacts = () => process.env.MOLDAVITE_E2E_ARTIFACTS;

/** Call a backend command through the page's own IPC bridge. */
export async function invoke(command, args = {}) {
  const result = await browser.executeAsync(
    (command, args, done) => {
      window.__TAURI_INTERNALS__
        .invoke(command, args)
        .then((value) => done({ value: value === undefined ? null : value }))
        .catch((error) => done({ error: String(error) }));
    },
    command,
    args
  );
  if (result && 'error' in result) throw new Error(`${command}: ${result.error}`);
  return result?.value;
}

export async function shot(name) {
  const file = path.join(artifacts(), 'screenshots', `${platformName}-${name}.png`);
  await browser.saveScreenshot(file);
  return file;
}

export function recordTiming(label, ms, extra = {}) {
  const file = path.join(artifacts(), 'timings.jsonl');
  fs.appendFileSync(file, JSON.stringify({ platform: platformName, label, ms, ...extra }) + '\n');
  console.log(`[timing] ${label}: ${Math.round(ms)} ms`);
}

export function note(label, value) {
  fs.appendFileSync(
    path.join(artifacts(), 'notes.jsonl'),
    JSON.stringify({ platform: platformName, label, value }) + '\n'
  );
}

export async function forgeDir() {
  return invoke('get_notes_directory');
}

export function readIfExists(file) {
  try {
    return fs.readFileSync(file, 'utf8');
  } catch {
    return null;
  }
}

/** Poll a Node-side condition (disk state) until it holds. */
export async function waitForDisk(check, message, timeout = 15000) {
  await browser.waitUntil(async () => Boolean(await check()), {
    timeout,
    interval: 250,
    timeoutMsg: message,
  });
}

export function listFiles(dir) {
  const out = [];
  const walk = (current, rel) => {
    for (const entry of fs.readdirSync(current, { withFileTypes: true })) {
      const next = rel ? `${rel}/${entry.name}` : entry.name;
      if (entry.isDirectory()) walk(path.join(current, entry.name), next);
      else out.push(next);
    }
  };
  if (fs.existsSync(dir)) walk(dir, '');
  return out.sort();
}

export async function pressKeys(...keys) {
  await browser.keys(keys);
}

/** Text of every visible toast right now. */
export async function toastTexts() {
  return browser.execute(() =>
    Array.from(
      document.querySelectorAll('.toast-container [role="status"], .toast-container [role="alert"]')
    )
      .map((node) => node.textContent?.trim() ?? '')
      .filter(Boolean)
  );
}

export async function waitForToast(pattern, timeout = 15000) {
  let seen = [];
  await browser.waitUntil(
    async () => {
      seen = await toastTexts();
      return seen.some((text) => pattern.test(text));
    },
    { timeout, interval: 200, timeoutMsg: `No toast matching ${pattern}` }
  );
  return seen.find((text) => pattern.test(text));
}

export async function bodyText() {
  return browser.execute(() => document.body.innerText);
}

export function isInside(child, parent) {
  const real = (p) => fs.realpathSync.native(p).toLowerCase();
  const relative = path.relative(real(parent), real(child));
  return relative === '' || (!relative.startsWith('..') && !path.isAbsolute(relative));
}

/** Every Markdown note under a Forge, keyed by path, outside hidden folders. */
export function forgeNotes(forge) {
  const out = {};
  for (const rel of listFiles(forge)) {
    if (!rel.endsWith('.md') || rel.split('/').some((part) => part.startsWith('.'))) continue;
    out[rel] = fs.readFileSync(path.join(forge, rel), 'utf8');
  }
  return out;
}

/** Write a file the way sync clients do: a temp file renamed over the target. */
export function writeLikeSyncClient(file, text) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  const temp = path.join(path.dirname(file), `.sync-${process.pid}-${Date.now()}.tmp`);
  fs.writeFileSync(temp, text);
  fs.renameSync(temp, file);
}
