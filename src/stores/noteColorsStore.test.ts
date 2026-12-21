import { beforeEach, describe, expect, it, vi } from 'vitest';
import { useNoteColorsStore } from './noteColorsStore';

const invokeMock = vi.fn();

vi.mock('@/lib/ipc', () => ({
  safeInvoke: (...args: unknown[]) => invokeMock(...args),
}));

function deferred<T>() {
  let resolve: (value: T) => void = () => {};
  const promise = new Promise<T>((done) => (resolve = done));
  return { promise, resolve };
}

const calls = (command: string) => invokeMock.mock.calls.filter(([name]) => name === command);

beforeEach(() => {
  invokeMock.mockReset();
  useNoteColorsStore.setState({ colors: {}, isLoading: true });
});

describe('note colors cache', () => {
  it('keeps a color chosen while an older full scan was still reading', async () => {
    const scan = deferred<Record<string, string>>();
    invokeMock.mockImplementation((command: string) =>
      command === 'get_all_note_colors' ? scan.promise : Promise.resolve(null)
    );
    const loading = useNoteColorsStore.getState().loadColors();
    await useNoteColorsStore.getState().setColor('notes/a.md', 'amber');
    scan.resolve({ 'notes/a.md': 'amber', 'notes/b.md': 'moss' });
    await loading;

    expect(useNoteColorsStore.getState().colors).toEqual({
      'notes/a.md': 'amber',
      'notes/b.md': 'moss',
    });
  });

  it('keeps a color whose save is still in flight when a later scan reads the old one', async () => {
    const save = deferred<null>();
    invokeMock.mockImplementation((command: string) => {
      if (command === 'set_note_color') return save.promise;
      return Promise.resolve({ 'notes/a.md': 'amber' });
    });
    const saving = useNoteColorsStore.getState().setColor('notes/a.md', 'amber');
    await useNoteColorsStore.getState().loadColors();
    save.resolve(null);
    await saving;

    expect(useNoteColorsStore.getState().colors['notes/a.md']).toBe('amber');
  });

  it('runs one full scan at a time and folds overlapping requests into one more', async () => {
    const scans = [deferred<Record<string, string>>(), deferred<Record<string, string>>()];
    let next = 0;
    invokeMock.mockImplementation(() => scans[next++]?.promise ?? Promise.resolve({}));
    const first = useNoteColorsStore.getState().loadColors();
    const second = useNoteColorsStore.getState().loadColors();
    const third = useNoteColorsStore.getState().loadColors();
    expect(calls('get_all_note_colors')).toHaveLength(1);

    scans[0].resolve({ 'notes/a.md': 'amber' });
    await vi.waitFor(() => expect(calls('get_all_note_colors')).toHaveLength(2));
    scans[1].resolve({ 'notes/a.md': 'moss' });
    await Promise.all([first, second, third]);

    expect(calls('get_all_note_colors')).toHaveLength(2);
    expect(useNoteColorsStore.getState().colors).toEqual({ 'notes/a.md': 'moss' });
  });

  it('refreshes only the named notes, and a newer refresh beats an older scan', async () => {
    useNoteColorsStore.setState({ colors: { 'notes/a.md': 'amber', 'notes/b.md': 'moss' } });
    const scan = deferred<Record<string, string>>();
    invokeMock.mockImplementation((command: string) => {
      if (command === 'get_all_note_colors') return scan.promise;
      return Promise.resolve({ 'notes/a.md': 'amber', 'notes/gone.md': null });
    });
    const loading = useNoteColorsStore.getState().loadColors();
    await useNoteColorsStore.getState().refreshColors(['notes/a.md', 'notes/gone.md']);

    expect(invokeMock).toHaveBeenCalledWith('get_note_colors', {
      paths: ['notes/a.md', 'notes/gone.md'],
    });
    expect(useNoteColorsStore.getState().colors['notes/a.md']).toBe('amber');

    scan.resolve({ 'notes/a.md': 'amber', 'notes/b.md': 'moss' });
    await loading;
    expect(useNoteColorsStore.getState().colors).toEqual({
      'notes/a.md': 'amber',
      'notes/b.md': 'moss',
    });
  });
});

describe('large outside bursts', () => {
  it('refreshes every changed note in bounded batches', async () => {
    const paths = Array.from({ length: 450 }, (_, index) => `notes/n${index}.md`);
    invokeMock.mockImplementation(async (_command: string, args: { paths: string[] }) =>
      Object.fromEntries(
        args.paths.map((path) => [path, path === 'notes/n449.md' ? 'honey' : null])
      )
    );

    await useNoteColorsStore.getState().refreshColors(paths);

    const batches = calls('get_note_colors').map(([, args]) => args.paths as string[]);
    expect(batches.every((batch) => batch.length <= 200)).toBe(true);
    expect(batches.flat()).toEqual(paths);
    expect(useNoteColorsStore.getState().colors['notes/n449.md']).toBe('honey');
  });

  it('falls back to one full scan when a burst names more notes than batching is worth', async () => {
    const paths = Array.from({ length: 1001 }, (_, index) => `notes/n${index}.md`);
    invokeMock.mockImplementation(async (command: string) =>
      command === 'get_all_note_colors' ? { 'notes/n1000.md': 'honey' } : {}
    );

    await useNoteColorsStore.getState().refreshColors(paths);

    expect(calls('get_note_colors')).toHaveLength(0);
    expect(calls('get_all_note_colors')).toHaveLength(1);
    expect(useNoteColorsStore.getState().colors).toEqual({ 'notes/n1000.md': 'honey' });
  });
});
