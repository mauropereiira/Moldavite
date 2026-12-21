import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { useTaskStatusStore } from './taskStatusStore';

const open = { totalTasks: 2, completedTasks: 1 };
const done = { totalTasks: 2, completedTasks: 2 };

beforeEach(() => {
  vi.useFakeTimers();
  useTaskStatusStore.getState().clearAll();
});

afterEach(() => {
  useTaskStatusStore.getState().clearAll();
  vi.useRealTimers();
});

it('publishes a burst of 5000 day summaries in one map update', () => {
  const { setTaskStatus, taskStatusByDate } = useTaskStatusStore.getState();
  let updates = 0;
  const unsubscribe = useTaskStatusStore.subscribe(() => updates++);
  for (let i = 0; i < 5000; i++) setTaskStatus(String(i), open);
  vi.runAllTimers();
  unsubscribe();
  expect(taskStatusByDate.size).toBe(0);
  expect(useTaskStatusStore.getState().taskStatusByDate.size).toBe(5000);
  expect(updates).toBe(1);
});

it('keeps newer edits and removals when the batch lands', () => {
  const { setTaskStatus, removeTaskStatus, hasIncompleteTasks } = useTaskStatusStore.getState();
  setTaskStatus('a', open);
  setTaskStatus('b', open);
  setTaskStatus('c', open);
  expect(hasIncompleteTasks('a')).toBe(true);
  setTaskStatus('a', done);
  removeTaskStatus('b');
  setTaskStatus('c', { totalTasks: 0, completedTasks: 0 });
  expect(hasIncompleteTasks('a')).toBe(false);
  vi.runAllTimers();
  expect([...useTaskStatusStore.getState().taskStatusByDate]).toEqual([['a', done]]);
});

it('drops pending dates on clear', () => {
  const { setTaskStatus, clearAll } = useTaskStatusStore.getState();
  setTaskStatus('a', open);
  clearAll();
  setTaskStatus('b', done);
  vi.runAllTimers();
  expect([...useTaskStatusStore.getState().taskStatusByDate]).toEqual([['b', done]]);
});
