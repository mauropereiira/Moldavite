import { fireEvent, render, screen, within } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { ManageForgesModal } from './ManageForgesModal';
import { useToastStore } from '@/stores';

const forge = vi.hoisted(() => ({
  deleteForge: vi.fn(async (_name: string) => undefined),
}));

vi.mock('@/stores', async () => {
  const actual = await vi.importActual<typeof import('@/stores')>('@/stores');
  return {
    ...actual,
    useForgeStore: () => ({
      forges: [
        { name: 'Default', path: '/f/Default', isActive: true, isSynced: false },
        { name: 'Work', path: '/f/Work', isActive: false, isSynced: false },
        {
          name: 'Phone',
          path: '/f/Phone',
          isActive: false,
          isSynced: false,
          openThroughFiles: true,
        },
        {
          id: 'folder:0123456789abcdef',
          name: 'Dropbox notes',
          path: '/dropbox/Dropbox notes',
          isActive: false,
          location: 'Dropbox notes',
          locationId: '0123456789abcdef',
        },
      ],
      forgesRoot: '/f',
      loadForges: vi.fn(async () => undefined),
      renameForge: vi.fn(),
      deleteForge: forge.deleteForge,
      setForgesRoot: vi.fn(),
      setSyncedForge: vi.fn(),
    }),
  };
});

function deleteButtons() {
  return screen.getAllByRole('button', { name: 'Delete' });
}

describe('ManageForgesModal', () => {
  beforeEach(() => {
    forge.deleteForge.mockClear();
    useToastStore.setState({ toasts: [] });
  });

  // WKWebView on iOS shows no window.confirm, so the delete did nothing there.
  it('confirms a delete in its own dialog', async () => {
    const confirm = vi.spyOn(window, 'confirm');
    render(<ManageForgesModal isOpen onClose={vi.fn()} />);

    fireEvent.click(deleteButtons()[1]);
    const dialog = screen.getByRole('dialog', { name: 'Delete the Forge "Work"?' });
    fireEvent.click(within(dialog).getByRole('button', { name: 'Delete Forge' }));

    expect(confirm).not.toHaveBeenCalled();
    await vi.waitFor(() => expect(forge.deleteForge).toHaveBeenCalledWith('Work'));
  });

  it('says why the active Forge cannot be deleted instead of ignoring the tap', () => {
    render(<ManageForgesModal isOpen onClose={vi.fn()} />);

    fireEvent.click(deleteButtons()[0]);

    expect(forge.deleteForge).not.toHaveBeenCalled();
    expect(useToastStore.getState().toasts[0]).toMatchObject({
      type: 'error',
      message: 'Switch to another Forge before deleting this one',
    });
  });

  // The same directory picked in Files: deleting it here would delete the open Forge.
  it('treats a Forge open through Files as open', () => {
    render(<ManageForgesModal isOpen onClose={vi.fn()} />);
    expect(screen.getByText('open in Files')).toBeTruthy();

    fireEvent.click(deleteButtons()[2]);

    expect(screen.queryByRole('dialog', { name: 'Delete the Forge "Phone"?' })).toBeNull();
    expect(forge.deleteForge).not.toHaveBeenCalled();
    expect(useToastStore.getState().toasts[0]).toMatchObject({
      type: 'error',
      message: 'Switch to another Forge before deleting this one',
    });
  });

  // A folder from Files belongs to the person: Moldavite may forget it, never rename or delete it.
  it('offers no rename or delete for a Forge in a folder from Files', () => {
    render(<ManageForgesModal isOpen onClose={vi.fn()} />);
    expect(deleteButtons()).toHaveLength(3);
    expect(screen.queryByText('Dropbox notes')).toBeNull();
  });

  it('closes with an ink Done, not an accent-filled one', () => {
    render(<ManageForgesModal isOpen onClose={vi.fn()} />);
    const done = screen.getByRole('button', { name: 'Done' });
    expect(done.style.background).toBe('');
    expect(done.style.color).toBe('var(--text-primary)');
  });
});
