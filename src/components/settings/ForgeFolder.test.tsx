import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { registerHeldSaves } from '@/lib/autosaveFlush';
import { GeneralSection } from './sections/GeneralSection';

const invoke = vi.hoisted(() =>
  vi.fn(async (command: string) =>
    command === 'preview_forges_folder'
      ? { path: '/Sync', selectedForge: 'Work', names: ['Home', 'Work'], active: 'Home' }
      : '/old'
  )
);
vi.mock('@/lib/ipc', () => ({ safeInvoke: invoke }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: async () => '/Sync/Work', save: vi.fn() }));

it('offers the parent and checks pending saves before switching', async () => {
  const saveNow = vi.fn(async () => {});
  const clear = registerHeldSaves({ saveNow, isPending: () => true });
  try {
    render(<GeneralSection />);
    expect(screen.getByRole('button', { name: 'Open in file manager' })).toBeEnabled();
    fireEvent.click(screen.getByRole('button', { name: 'Change' }));
    expect(await screen.findByText(/Home, Work/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Use parent folder' }));
    await waitFor(() => expect(saveNow).toHaveBeenCalled());
    expect(invoke).not.toHaveBeenCalledWith('set_forges_root', expect.anything());
  } finally {
    clear();
  }
});
