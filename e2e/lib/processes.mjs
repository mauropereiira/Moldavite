/**
 * The app a session launched must be gone before the next one starts: the
 * single-instance plugin hands a second launch to any copy still running, and
 * that launch exits before WebDriver ever sees it. WebKitWebDriver forgets the
 * app when closing the window drops its inspector connection, and a Tauri app
 * outlives its closed webview, so the suite reaps what it started itself.
 */
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';

export function descendantsIn(rows, root) {
  const children = new Map();
  for (const { pid, ppid } of rows) {
    if (!children.has(ppid)) children.set(ppid, []);
    children.get(ppid).push(pid);
  }
  const found = [];
  const pending = [...(children.get(root) ?? [])];
  while (pending.length) {
    const pid = pending.pop();
    found.push(pid);
    pending.push(...(children.get(pid) ?? []));
  }
  return found;
}

export function launchedBy(rows, root) {
  return rows.filter(({ ppid }) => ppid === root).flatMap(({ pid }) => descendantsIn(rows, pid));
}

export function processTable() {
  return execFileSync('ps', ['-A', '-o', 'pid=,ppid='], { encoding: 'utf8' })
    .trim()
    .split('\n')
    .map((line) => line.trim().split(/\s+/).map(Number))
    .map(([pid, ppid]) => ({ pid, ppid }));
}

export function processTree(root) {
  return descendantsIn(processTable(), root);
}

export function isAlive(pid) {
  try {
    process.kill(pid, 0);
  } catch (error) {
    return error.code === 'EPERM';
  }
  try {
    return !/^\d+ \(.*\) Z/.test(fs.readFileSync(`/proc/${pid}/stat`, 'utf8'));
  } catch {
    return true;
  }
}

export function killAll(pids) {
  for (const pid of pids) {
    try {
      process.kill(pid, 'SIGKILL');
    } catch (error) {
      if (error.code !== 'ESRCH') throw error;
    }
  }
}

export async function reap(pids, timeoutMs = 10000) {
  killAll(pids);
  const deadline = Date.now() + timeoutMs;
  while (pids.some(isAlive)) {
    if (Date.now() > deadline)
      throw new Error(`Processes ${pids.filter(isAlive)} outlived SIGKILL`);
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
}
