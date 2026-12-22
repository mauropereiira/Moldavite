import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import test from 'node:test';

import { descendantsIn, isAlive, launchedBy, processTree, reap } from './processes.mjs';

test('finds every process below the root, and nothing beside it', () => {
  const rows = [
    { pid: 10, ppid: 1 },
    { pid: 11, ppid: 10 },
    { pid: 12, ppid: 11 },
    { pid: 13, ppid: 12 },
    { pid: 14, ppid: 11 },
    { pid: 20, ppid: 1 },
    { pid: 21, ppid: 20 },
  ];
  assert.deepEqual(descendantsIn(rows, 10).sort(), [11, 12, 13, 14]);
  assert.deepEqual(descendantsIn(rows, 99), []);
});

test("finds what the driver's own driver launched, leaving that driver running", () => {
  const rows = [
    { pid: 10, ppid: 1 },
    { pid: 11, ppid: 10 },
    { pid: 12, ppid: 11 },
    { pid: 13, ppid: 12 },
    { pid: 14, ppid: 11 },
  ];
  assert.deepEqual(launchedBy(rows, 10).sort(), [12, 13, 14]);
});

test(
  'reaps the processes a killed driver leaves behind',
  { skip: process.platform === 'win32' },
  async () => {
    const driver = spawn('sh', ['-c', 'sleep 60 & sleep 60 & wait'], { stdio: 'ignore' });
    let tree = [];
    for (let tries = 0; tree.length < 2 && tries < 50; tries++) {
      await new Promise((resolve) => setTimeout(resolve, 50));
      tree = processTree(driver.pid);
    }
    assert.equal(tree.length, 2, `expected two children, found ${tree}`);

    driver.kill('SIGKILL');
    await new Promise((resolve) => driver.once('exit', resolve));
    assert.ok(tree.every(isAlive), 'the children outlive their driver');

    await reap(tree);
    assert.deepEqual(tree.filter(isAlive), []);
  }
);
