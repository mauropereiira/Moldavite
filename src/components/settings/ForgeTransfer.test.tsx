import userEvent from '@testing-library/user-event';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { registerHeldSaves } from '@/lib/autosaveFlush';
import { SettingsData } from './SettingsData';

const invoke = vi.hoisted(() => vi.fn());
const open = vi.hoisted(() => vi.fn());
const toast = vi.hoisted(() => ({ success: vi.fn(), error: vi.fn() }));
vi.mock('@/lib/platform', () => ({ isMobilePlatform: () => true }));
vi.mock('@/lib/ipc', () => ({ safeInvoke: (...args: unknown[]) => invoke(...args) }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open, save: vi.fn() }));
vi.mock('@/hooks/useToast', () => ({ useToast: () => toast }));

const saveNow = vi.fn(async () => {});
let unregister: () => void;
beforeEach(() => {
  vi.clearAllMocks();
  open.mockResolvedValue(null);
  invoke.mockReset().mockResolvedValue(true);
  unregister = registerHeldSaves({ saveNow, isPending: () => true });
});
afterEach(() => unregister());

it.each(['Import Forge', /Import encrypted backup/, /Import settings/])(
  'uses Files without filters and cancels %s',
  async (name) => {
    render(<SettingsData />);
    fireEvent.click(screen.getByRole('button', { name }));
    await waitFor(() => expect(open).toHaveBeenCalled());
    expect(open.mock.calls[0][0].filters).toBeUndefined();
    expect(invoke).not.toHaveBeenCalled();
  }
);

it('blocks backup while saves are held', async () => {
  render(<SettingsData />);
  fireEvent.click(screen.getByRole('button', { name: 'Export Forge' }));
  await waitFor(() => expect(saveNow).toHaveBeenCalled());
  expect(invoke).not.toHaveBeenCalled();
});

it('protects settings against reload with unsaved edits', async () => {
  open.mockResolvedValue('file:///tmp/My%20settings.json');
  invoke.mockResolvedValue(
    JSON.stringify({
      app: 'moldavite',
      kind: 'settings',
      entries: { 'moldavite-theme': 'changed' },
    })
  );
  localStorage.removeItem('moldavite-theme');
  render(<SettingsData />);
  fireEvent.click(screen.getByRole('button', { name: /Import settings/ }));
  await waitFor(() => expect(saveNow).toHaveBeenCalled());
  expect(localStorage.getItem('moldavite-theme')).toBeNull();
});

it('blocks merge while saves are held', async () => {
  open.mockResolvedValue('file:///tmp/My%20Forge.zip');
  invoke.mockResolvedValue({
    newName: 'My Forge',
    currentName: 'Work',
    counts: {
      dailyNotes: 1,
      weeklyNotes: 0,
      standaloneNotes: 0,
      templates: 0,
      images: 1,
      bytes: 42,
      skipped: 0,
    },
    conflicts: 0,
  });
  render(<SettingsData />);
  fireEvent.click(screen.getByRole('button', { name: 'Import Forge' }));
  fireEvent.click(await screen.findByText(/Merge into/));
  fireEvent.click(screen.getByRole('button', { name: 'Import' }));
  await waitFor(() => expect(saveNow).toHaveBeenCalled());
  expect(toast.success).not.toHaveBeenCalled();
});

const sample = {
  newName: 'Work 2',
  currentName: 'Work',
  conflicts: 1,
  currentNotes: 9,
  currentImages: 5,
  selection: false,
  canReplace: true,
  legacy: true,
  counts: {
    dailyNotes: 1,
    weeklyNotes: 2,
    standaloneNotes: 3,
    images: 4,
    templates: 5,
    skipped: 0,
    bytes: 42,
  },
};

async function showArchive(selection = false, warning?: string) {
  unregister();
  open.mockResolvedValue('file:///tmp/Work.zip');
  invoke
    .mockResolvedValueOnce({ ...sample, selection, canReplace: !selection })
    .mockResolvedValueOnce({ ...sample.counts, skipped: 1, warning });
  render(<SettingsData />);
  fireEvent.click(screen.getByRole('button', { name: 'Import Forge' }));
  expect(await screen.findByRole('radio', { name: /New Forge “Work 2”/ })).toBeChecked();
  expect(screen.getByText(/2 weekly notes, 4 images, 5 templates/)).toHaveTextContent('42 bytes');
  expect(screen.getByText(/1 conflict in/)).toBeInTheDocument();
  expect(invoke).toHaveBeenCalledTimes(1);
  expect(invoke).toHaveBeenCalledWith(
    'import_notes',
    expect.objectContaining({ transfer: expect.objectContaining({ mode: 'preview' }) })
  );
}

it('previews before importing to a new Forge and reports skipped files', async () => {
  await showArchive();
  fireEvent.click(screen.getByRole('button', { name: 'Import' }));
  expect(await screen.findByText(/1 file.*skipped/)).toBeInTheDocument();
  expect(invoke).toHaveBeenLastCalledWith(
    'import_notes',
    expect.objectContaining({ transfer: { mode: 'new', expected: sample } })
  );
  expect(screen.getByRole('button', { name: 'Open Work 2' })).toBeEnabled();
});

it('requires a separate confirmation with deletion counts for legacy replacement', async () => {
  await showArchive();
  fireEvent.click(screen.getByRole('radio', { name: /Replace in/ }));
  fireEvent.click(screen.getByRole('button', { name: 'Review replacement' }));
  expect(screen.getByRole('alert')).toHaveTextContent('9 existing note files and 5 images');
  expect(invoke).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByRole('button', { name: 'Replace all' }));
  await screen.findByText('Import complete');
  expect(invoke).toHaveBeenLastCalledWith(
    'import_notes',
    expect.objectContaining({ transfer: { mode: 'replace', expected: sample } })
  );
});

it('cannot replace with a selection', async () => {
  await showArchive(true);
  expect(screen.getByRole('radio', { name: /Replace in/ })).toBeDisabled();
});

it('previews the encrypted backup before restoring', async () => {
  unregister();
  open.mockResolvedValue('file:///tmp/My%20Forge.moldavite-backup');
  invoke.mockResolvedValueOnce(sample);
  render(<SettingsData />);
  fireEvent.click(screen.getByRole('button', { name: 'Import encrypted backup' }));
  fireEvent.change(await screen.findByPlaceholderText('Enter password'), {
    target: { value: 'backup password' },
  });
  fireEvent.click(screen.getByRole('button', { name: 'Preview' }));
  expect(await screen.findByRole('radio', { name: /New Forge/ })).toBeChecked();
  expect(invoke).toHaveBeenCalledWith(
    'import_encrypted_backup',
    expect.objectContaining({
      backupPath: 'file:///tmp/My%20Forge.moldavite-backup',
      password: 'backup password',
      transfer: expect.objectContaining({ mode: 'preview' }),
    })
  );
});

it.each([
  ['Export Forge', false],
  ['Share Forge', true],
] as const)('uses the native document plugin for %s', async (name, share) => {
  unregister();
  invoke.mockResolvedValue(false);
  render(<SettingsData />);
  fireEvent.click(screen.getByRole('button', { name }));
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith('export_mobile_document', {
      request: { kind: 'notes' },
      ...(share ? { share: true } : {}),
    })
  );
  expect(toast.success).not.toHaveBeenCalled();
});

it('focuses Back after reviewing replacement by keyboard', async () => {
  const user = userEvent.setup();
  await showArchive();
  await user.click(screen.getByRole('radio', { name: /Replace in/ }));
  await new Promise(requestAnimationFrame);
  screen.getByRole('button', { name: 'Review replacement' }).focus();
  await user.keyboard('{Enter}');
  await screen.findByRole('button', { name: 'Replace all' });
  await new Promise(requestAnimationFrame);
  expect(screen.getByRole('button', { name: 'Back' })).toHaveFocus();
  await user.keyboard('{Enter}');
  expect(screen.getByRole('button', { name: 'Review replacement' })).toBeVisible();
  expect(invoke).toHaveBeenCalledTimes(1);
});

it('shows cleanup warnings beside the committed import', async () => {
  await showArchive(false, 'Recovery files retained');
  fireEvent.click(screen.getByRole('radio', { name: /Merge into/ }));
  fireEvent.click(screen.getByRole('button', { name: 'Import' }));
  await screen.findByText('Import complete');
  expect(screen.getByRole('alert')).toHaveTextContent('Recovery files retained');
  expect(screen.getByRole('button', { name: 'Reload Forge' })).toBeEnabled();
});

it('counts a single note file and image in the singular before replacing, and drops a zero skip count', async () => {
  unregister();
  open.mockResolvedValue('file:///tmp/Work.zip');
  invoke
    .mockResolvedValueOnce({ ...sample, currentNotes: 1, currentImages: 1 })
    .mockResolvedValueOnce(sample.counts);
  render(<SettingsData />);
  fireEvent.click(screen.getByRole('button', { name: 'Import Forge' }));
  fireEvent.click(await screen.findByRole('radio', { name: /Replace in/ }));
  fireEvent.click(screen.getByRole('button', { name: 'Review replacement' }));
  expect(screen.getByRole('alert')).toHaveTextContent('the 1 existing note file and 1 image,');
  fireEvent.click(screen.getByRole('button', { name: 'Replace all' }));
  await screen.findByText('Import complete');
  expect(screen.queryByText(/skipped/)).toBeNull();
});

it('moves focus to the result heading and announces what was imported', async () => {
  await showArchive();
  // The dialog's opening focus runs on the next frame, long before a person
  // can press Import; jsdom 31 runs frames on its own clock, so wait for it.
  await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
  expect(screen.getByRole('status')).toBeEmptyDOMElement();
  const importButton = screen.getByRole('button', { name: 'Import' });
  importButton.focus();
  fireEvent.click(importButton);

  const heading = await screen.findByRole('heading', { name: 'Import complete' });
  await waitFor(() => expect(heading).toHaveFocus());
  expect(screen.getByRole('status')).toHaveTextContent('Imported into Work 2.');
  expect(screen.getByRole('status')).toHaveTextContent('3 notes, 1 daily note, 2 weekly notes');
});
