/**
 * A seam for settling the debounced autosave from outside React.
 *
 * `useAutoSave` owns the pending write, but a Forge switch tears the window
 * down with `window.location.reload()`, which never runs React cleanup — so the
 * hook's own unmount flush cannot save us there. Registering the flush here
 * lets non-React code (stores, shutdown paths) await it before the page goes.
 * Saves held for retry after a failed leave (`lib/leaveSave.ts`) register here
 * too, so closing the window retries them and stays open while any still fails.
 */

type Flush = () => Promise<void>;
type PendingProbe = () => string | null;
type ResetBaseline = (noteId: string, content: string, keepNewerEdits?: boolean) => void;
interface PathChangeController {
  begin: (noteId: string) => void;
  commit: (oldId: string, newId: string) => Promise<void>;
  abort: (noteId: string) => Promise<void>;
}
interface HeldSaves {
  /** Attempt every held save once, now. */
  saveNow: () => Promise<void>;
  isPending: () => boolean;
}
interface AutosaveCloseWindow {
  onCloseRequested: (
    handler: (event: { preventDefault: () => void }) => void | Promise<void>
  ) => Promise<() => void>;
  destroy: () => Promise<void>;
}

let flush: Flush | null = null;
let pendingProbe: PendingProbe | null = null;
let resetBaseline: ResetBaseline | null = null;
let pathChangeController: PathChangeController | null = null;
let heldSaves: HeldSaves | null = null;
let structuralChangeTail = Promise.resolve();

/** Serialize operations that temporarily change or remove a note's disk address. */
export async function acquireAutosavePathChange(): Promise<() => void> {
  let release!: () => void;
  const previous = structuralChangeTail;
  structuralChangeTail = new Promise<void>((resolve) => {
    release = resolve;
  });
  await previous;
  return release;
}

/** Prevent native close until structural work and every owed write have settled. */
export function registerAutosaveCloseGuard(appWindow: AutosaveCloseWindow): Promise<() => void> {
  let closing = false;
  return appWindow.onCloseRequested(async (event) => {
    event.preventDefault();
    if (closing) return;
    closing = true;
    try {
      while (true) {
        const observedTail = structuralChangeTail;
        await observedTail;
        await flushPendingAutosave();
        await saveHeldNow();
        if (observedTail !== structuralChangeTail) continue;
        if (getPendingAutosaveNoteId() === null && !heldSaves?.isPending()) {
          await appWindow.destroy();
        }
        break;
      }
    } finally {
      closing = false;
    }
  });
}

/** Register the active flush. Returns an unregister function for cleanup. */
export function registerAutosaveFlush(fn: Flush): () => void {
  flush = fn;
  return () => {
    if (flush === fn) flush = null;
  };
}

/** Settle any pending autosave. Resolves immediately when nothing is owed. */
export async function flushPendingAutosave(): Promise<void> {
  try {
    await flush?.();
  } catch (error) {
    // Never block navigation on a failed write; the hook already surfaces it.
    console.error('[autosaveFlush] flush failed:', error);
  }
}

/**
 * Settle owed writes as soon as the page is hidden. iOS suspends a backgrounded
 * webview and may kill it without any further event, so the debounce may never fire.
 */
export function flushAutosaveWhenHidden(): () => void {
  // Held saves also write every dirty tab, so they wait for the pending one.
  const flushAll = () => {
    void flushPendingAutosave().then(saveHeldNow);
  };
  const onVisibilityChange = () => {
    if (document.visibilityState === 'hidden') flushAll();
  };
  const onPageHide = flushAll;
  document.addEventListener('visibilitychange', onVisibilityChange);
  window.addEventListener('pagehide', onPageHide);
  return () => {
    document.removeEventListener('visibilitychange', onVisibilityChange);
    window.removeEventListener('pagehide', onPageHide);
  };
}

export function registerHeldSaves(saves: HeldSaves): () => void {
  heldSaves = saves;
  return () => {
    if (heldSaves === saves) heldSaves = null;
  };
}

async function saveHeldNow(): Promise<void> {
  try {
    await heldSaves?.saveNow();
  } catch (error) {
    console.error('[autosaveFlush] held save failed:', error);
  }
}

/**
 * Settle every owed write, held saves included, before a reload or relaunch that
 * skips React cleanup, and refuse with `action` named while any note is still
 * unsaved. A failed leave save is held in `leaveSave.ts`, not by autosave.
 */
export async function settleOwedWritesFor(action: string): Promise<void> {
  await flushPendingAutosave();
  const pendingNoteId = getPendingAutosaveNoteId();
  if (pendingNoteId) {
    throw new Error(`${action} cancelled because ${pendingNoteId} could not be saved`);
  }
  await saveHeldNow();
  if (heldSaves?.isPending()) {
    throw new Error(`${action} cancelled because a note could not be saved`);
  }
}

export function registerAutosavePendingProbe(fn: PendingProbe): () => void {
  pendingProbe = fn;
  return () => {
    if (pendingProbe === fn) pendingProbe = null;
  };
}

export function getPendingAutosaveNoteId(): string | null {
  return pendingProbe?.() ?? null;
}

export function registerAutosaveBaselineReset(fn: ResetBaseline): () => void {
  resetBaseline = fn;
  return () => {
    if (resetBaseline === fn) resetBaseline = null;
  };
}

/**
 * Treat `content` as the note's saved body. With `keepNewerEdits`, a write owed for
 * different text (typed while `content` was being written) is kept rather than dropped.
 */
export function resetAutosaveBaseline(
  noteId: string,
  content: string,
  keepNewerEdits = false
): void {
  resetBaseline?.(noteId, content, keepNewerEdits);
}

export function registerAutosavePathChange(controller: PathChangeController): () => void {
  pathChangeController = controller;
  return () => {
    if (pathChangeController === controller) pathChangeController = null;
  };
}

/** Hold edits under an address while a structural move is in flight. */
export function beginAutosavePathChange(noteId: string): void {
  pathChangeController?.begin(noteId);
}

/** Readdress and persist any edit made while the file was moving. */
export async function commitAutosavePathChange(oldId: string, newId: string): Promise<void> {
  await pathChangeController?.commit(oldId, newId);
}

/** Resume the old address and persist held edits after a failed move. */
export async function abortAutosavePathChange(noteId: string): Promise<void> {
  await pathChangeController?.abort(noteId);
}
