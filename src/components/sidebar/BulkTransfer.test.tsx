import { beforeEach, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { BulkExportModal } from './BulkExportModal';
import { useNoteStore, useNoteSelectionStore } from '@/stores';

const write = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: async () => '/out', save: vi.fn() }));
vi.mock('@tauri-apps/api/path', () => ({ join: async (...parts: string[]) => parts.join('/') }));
vi.mock('@/lib/ipc', () => ({
  safeInvoke: (command: string, args: { path: string }) =>
    command === 'check_bulk_export' ? '# note' : write(args.path),
}));

beforeEach(() => vi.clearAllMocks());
async function exportPaths(paths: string[], locked = false) {
  useNoteStore.setState({
    notes: paths.map((path) => ({
      path,
      name: path.slice(path.lastIndexOf('/') + 1),
      isDaily: path.startsWith('daily/'),
      isWeekly: false,
      isLocked: locked,
      folderPath: path.split('/').slice(1, -1).join('/'),
    })),
  });
  useNoteSelectionStore.getState().replace(paths);
  render(<BulkExportModal isOpen onClose={vi.fn()} />);
  const user = userEvent.setup();
  await user.click(screen.getByRole('radio', { name: /Plaintext/ }));
  await user.click(screen.getByRole('button', { name: /Choose folder/ }));
}
it('refuses locked selections before reading plaintext', async () => {
  await exportPaths(['notes/private.md'], true);
  expect(write).not.toHaveBeenCalled();
});
it.each([
  ['notes/A/map.md', 'notes/A_map.md'],
  ['notes/2026-01-01.md', 'daily/2026-01-01.md'],
])('disambiguates %s and %s', async (a, b) => {
  await exportPaths([a, b]);
  expect(new Set(write.mock.calls.map((call) => call[0])).size).toBe(2);
});
