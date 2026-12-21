/**
 * In-memory task completion summaries keyed by stable note id.
 * Values are derived from editor content and are discarded with the session; removing
 * a note must remove its summary rather than leaving aggregate state behind.
 */

import { create } from 'zustand';

interface TaskStatus {
  totalTasks: number;
  completedTasks: number;
}

interface TaskStatusState {
  /** Map of date string (YYYY-MM-DD) to task status */
  taskStatusByDate: Map<string, TaskStatus>;

  setTaskStatus: (date: string, status: TaskStatus) => void;

  /** Removes task status for a specific date (when note is deleted/emptied) */
  removeTaskStatus: (date: string) => void;

  hasIncompleteTasks: (date: string) => boolean;

  clearAll: () => void;
}

export const useTaskStatusStore = create<TaskStatusState>((set, get) => {
  const pending = new Map<string, TaskStatus>();
  let frame: number | undefined;

  const flush = () => {
    frame = undefined;
    const taskStatusByDate = new Map(get().taskStatusByDate);
    for (const [date, status] of pending) {
      if (status.totalTasks === 0) taskStatusByDate.delete(date);
      else taskStatusByDate.set(date, status);
    }
    pending.clear();
    set({ taskStatusByDate });
  };

  return {
    taskStatusByDate: new Map(),

    setTaskStatus: (date, status) => {
      pending.set(date, status);
      frame ??= requestAnimationFrame(flush);
    },

    removeTaskStatus: (date) => get().setTaskStatus(date, { totalTasks: 0, completedTasks: 0 }),

    hasIncompleteTasks: (date) => {
      const status = pending.get(date) ?? get().taskStatusByDate.get(date);
      return !!status && status.totalTasks > status.completedTasks;
    },

    clearAll: () => {
      if (frame !== undefined) cancelAnimationFrame(frame);
      frame = undefined;
      pending.clear();
      set({ taskStatusByDate: new Map() });
    },
  };
});
