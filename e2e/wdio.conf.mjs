import { spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { prepareEnvironment } from './lib/environment.mjs';
import { killAll, launchedBy, processTable, processTree, reap } from './lib/processes.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, '..');
const artifacts = path.join(here, 'artifacts');
const exe = process.platform === 'win32' ? 'moldavite.exe' : 'moldavite';
const application =
  process.env.MOLDAVITE_E2E_APP ?? path.join(repo, 'src-tauri', 'target', 'debug', exe);
// Resolved through PATH: the run swaps HOME, so ~/.cargo/bin would point into the temp profile.
const tauriDriver = process.env.TAURI_DRIVER ?? 'tauri-driver';

let driver;
let sessionApps = [];
const tracksProcesses = process.platform !== 'win32';

function waitForPort(port, timeoutMs) {
  const deadline = Date.now() + timeoutMs;
  return new Promise((resolve, reject) => {
    const attempt = () => {
      const socket = net.connect(port, '127.0.0.1');
      socket.once('connect', () => {
        socket.end();
        resolve();
      });
      socket.once('error', () => {
        socket.destroy();
        if (Date.now() > deadline) reject(new Error(`tauri-driver never listened on ${port}`));
        else setTimeout(attempt, 200);
      });
    };
    attempt();
  });
}

function safeName(title) {
  return title.replace(/[^\p{L}\p{N}]+/gu, '-').slice(0, 80);
}

export const config = {
  runner: 'local',
  hostname: '127.0.0.1',
  port: 4444,
  specs: ['./specs/*.e2e.mjs'],
  maxInstances: 1,
  capabilities: [
    {
      maxInstances: 1,
      'tauri:options': { application },
    },
  ],
  logLevel: 'warn',
  outputDir: path.join(artifacts, 'wdio-logs'),
  bail: 0,
  waitforTimeout: 15000,
  connectionRetryTimeout: 120000,
  connectionRetryCount: 0,
  // The workflow runs the suite under xvfb-run with D-Bus, which the app needs.
  displayServerEnabled: false,
  framework: 'mocha',
  reporters: ['spec'],
  mochaOpts: { ui: 'bdd', timeout: 600000 },

  onPrepare() {
    fs.rmSync(artifacts, { recursive: true, force: true });
    fs.mkdirSync(path.join(artifacts, 'screenshots'), { recursive: true });
    const prepared = prepareEnvironment();
    process.env.MOLDAVITE_E2E_ARTIFACTS = artifacts;
    fs.writeFileSync(
      path.join(artifacts, 'environment.json'),
      JSON.stringify({ application, platform: process.platform, ...prepared }, null, 2)
    );
    if (!fs.existsSync(application))
      throw new Error(`Build the app first: ${application} is missing`);
  },

  async beforeSession(_config, _caps, specs) {
    const spec = path.basename(specs[0] ?? 'spec', '.e2e.mjs');
    const log = fs.openSync(path.join(artifacts, `app-${spec}.log`), 'a');
    const args = process.env.MOLDAVITE_E2E_NATIVE_DRIVER
      ? ['--native-driver', process.env.MOLDAVITE_E2E_NATIVE_DRIVER]
      : [];
    driver = spawn(tauriDriver, args, { stdio: ['ignore', log, log], env: process.env });
    // A session that never starts skips afterSession; the worker's exit still takes everything down.
    process.once('exit', () => {
      if (tracksProcesses && driver.pid) killAll(processTree(driver.pid));
      driver.kill('SIGKILL');
    });
    driver.on('error', (error) => fs.writeSync(log, `tauri-driver failed to start: ${error}\n`));
    await waitForPort(4444, 30000);
  },

  beforeCommand(name) {
    if (name === 'deleteSession' && tracksProcesses && driver?.pid) {
      sessionApps = launchedBy(processTable(), driver.pid);
    }
  },

  async afterCommand(name) {
    if (name === 'deleteSession' && sessionApps.length) {
      await reap(sessionApps);
      sessionApps = [];
    }
  },

  async afterTest(test, _context, { passed }) {
    if (passed) return;
    const name = safeName(`${test.parent}-${test.title}`);
    const dir = path.join(artifacts, 'failures');
    fs.mkdirSync(dir, { recursive: true });
    try {
      await browser.saveScreenshot(path.join(dir, `${name}.png`));
      fs.writeFileSync(path.join(dir, `${name}.html`), await browser.getPageSource());
    } catch (error) {
      fs.writeFileSync(path.join(dir, `${name}.error.txt`), String(error));
    }
  },

  async afterSession() {
    const left = tracksProcesses && driver?.pid ? processTree(driver.pid) : [];
    driver?.kill();
    await reap(left);
  },
};
