import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';

import { prepareEnvironment } from './environment.mjs';

test('a Linux run gets a throwaway HOME and XDG tree inside the temp folder', () => {
  const env = { HOME: '/home/real-user' };
  const prepared = prepareEnvironment(env, 'linux');
  try {
    const tmp = fs.realpathSync(os.tmpdir());
    for (const key of ['HOME', 'XDG_CONFIG_HOME', 'XDG_DATA_HOME', 'XDG_CACHE_HOME']) {
      assert.ok(fs.realpathSync(path.dirname(env.HOME)).startsWith(tmp), key);
      assert.ok(env[key].startsWith(env.HOME), key);
    }
    assert.equal(prepared.configFile, path.join(env.HOME, '.config', 'Moldavite', 'config.json'));
    assert.equal(prepared.documents, path.join(env.HOME, 'Documents'));
    assert.ok(fs.existsSync(prepared.documents));
    assert.match(
      fs.readFileSync(path.join(env.XDG_CONFIG_HOME, 'user-dirs.dirs'), 'utf8'),
      /XDG_DOCUMENTS_DIR="\$HOME\/Documents"/
    );
    assert.ok(!fs.existsSync(prepared.configFile), 'Linux starts without a config');
    assert.ok(env.MOLDAVITE_E2E_FORGES.startsWith(prepared.base));
  } finally {
    fs.rmSync(prepared.base, { recursive: true, force: true });
  }
});

test('Windows refuses to clear a real profile outside CI', () => {
  assert.throws(() => prepareEnvironment({}, 'win32'), /MOLDAVITE_E2E_ALLOW_PROFILE/);
});

test('macOS is refused because tauri-driver cannot drive WKWebView', () => {
  assert.throws(() => prepareEnvironment({}, 'darwin'), /does not support darwin/);
});
