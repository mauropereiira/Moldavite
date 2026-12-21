import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

export const IDENTIFIER = 'app.moldavite';

function windowsDocuments() {
  const result = spawnSync(
    'powershell.exe',
    ['-NoProfile', '-Command', "[Environment]::GetFolderPath('MyDocuments')"],
    { encoding: 'utf8' }
  );
  const documents = result.stdout.trim();
  if (!documents) throw new Error('Cannot find the Documents folder');
  return documents;
}

/**
 * Where the app keeps its config, data and default Forges for the given
 * environment. Mirrors the `dirs` crate: XDG on Linux, known folders on
 * Windows.
 */
export function appLocations(env = process.env, platform = process.platform) {
  if (platform === 'linux') {
    const config = path.join(env.XDG_CONFIG_HOME, 'Moldavite');
    return {
      configFile: path.join(config, 'config.json'),
      profileDirs: [
        config,
        path.join(env.XDG_DATA_HOME, 'Moldavite'),
        path.join(env.XDG_DATA_HOME, IDENTIFIER),
        path.join(env.XDG_CACHE_HOME, IDENTIFIER),
      ],
      documents: path.join(env.HOME, 'Documents'),
    };
  }
  if (platform === 'win32') {
    return {
      configFile: path.join(env.APPDATA, 'Moldavite', 'config.json'),
      profileDirs: [
        path.join(env.APPDATA, 'Moldavite'),
        path.join(env.APPDATA, IDENTIFIER),
        path.join(env.LOCALAPPDATA, IDENTIFIER),
      ],
      documents: windowsDocuments(),
    };
  }
  throw new Error(`tauri-driver does not support ${platform}`);
}

/**
 * Give the run a fresh profile. Linux gets a throwaway HOME and XDG tree, so
 * nothing outside the temp folder is touched. Windows resolves its folders
 * through the shell, not the environment, so there the suite clears the app's
 * own profile folders instead, and refuses unless it runs on a disposable CI
 * machine or the caller opts in.
 */
export function prepareEnvironment(env = process.env, platform = process.platform) {
  if (platform === 'win32' && !env.CI && env.MOLDAVITE_E2E_ALLOW_PROFILE !== '1') {
    throw new Error(
      'On Windows the suite clears the Moldavite profile of the current user. ' +
        'Run it on CI, or set MOLDAVITE_E2E_ALLOW_PROFILE=1 on a throwaway account.'
    );
  }
  if (platform !== 'linux' && platform !== 'win32') {
    throw new Error(`tauri-driver does not support ${platform}`);
  }
  const base = fs.mkdtempSync(path.join(os.tmpdir(), 'moldavite-e2e-'));
  if (platform === 'linux') {
    const home = path.join(base, 'home');
    Object.assign(env, {
      HOME: home,
      XDG_CONFIG_HOME: path.join(home, '.config'),
      XDG_DATA_HOME: path.join(home, '.local', 'share'),
      XDG_CACHE_HOME: path.join(home, '.cache'),
    });
    fs.mkdirSync(path.join(home, 'Documents'), { recursive: true });
    fs.mkdirSync(env.XDG_CONFIG_HOME, { recursive: true });
    fs.writeFileSync(
      path.join(env.XDG_CONFIG_HOME, 'user-dirs.dirs'),
      'XDG_DOCUMENTS_DIR="$HOME/Documents"\n'
    );
  }
  const locations = appLocations(env, platform);
  for (const dir of locations.profileDirs) {
    fs.rmSync(dir, { recursive: true, force: true });
  }
  const forges = path.join(base, 'forges');
  fs.mkdirSync(forges, { recursive: true });
  // Linux starts with no config at all, the real first launch. On Windows the
  // default Forge would land in the account's own Documents, so point the
  // Forges root at the temp folder before the app first starts.
  if (platform === 'win32') {
    fs.mkdirSync(path.dirname(locations.configFile), { recursive: true });
    fs.writeFileSync(
      locations.configFile,
      JSON.stringify({ notesDirectory: null, forgesRoot: forges, activeForge: 'Default' })
    );
  }
  Object.assign(env, {
    MOLDAVITE_E2E_BASE: base,
    MOLDAVITE_E2E_FORGES: forges,
    MOLDAVITE_E2E_CONFIG: locations.configFile,
    MOLDAVITE_E2E_DOCUMENTS: locations.documents,
  });
  return { base, forges, ...locations };
}
