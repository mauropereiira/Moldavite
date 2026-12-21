import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useForgeStore } from '@/stores/forgeStore';
import FolderForgeControl from './FolderForgeControl';

vi.mock('@/hooks/useToast', () => ({
  useToast: () => ({ success: vi.fn(), error: vi.fn() }),
}));

const original = useForgeStore.getState();
const pickFolderForge = vi.fn(async (_intent: unknown) => [] as never[]);
const forgetFolderForge = vi.fn(async (_location: string) => undefined);

beforeEach(() => {
  pickFolderForge.mockClear();
  forgetFolderForge.mockClear();
  useForgeStore.setState({
    forges: [
      { id: 'Default', name: 'Default', path: '/f/Default', isActive: true },
      {
        id: 'folder:0123456789abcdef/Work',
        name: 'Work',
        path: '/d/Moldavite/Work',
        isActive: false,
        location: 'Moldavite',
        locationId: '0123456789abcdef',
      },
      {
        id: 'folder:0123456789abcdef/Personal',
        name: 'Personal',
        path: '/d/Moldavite/Personal',
        isActive: false,
        location: 'Moldavite',
        locationId: '0123456789abcdef',
      },
      {
        id: 'folder:fedcba9876543210',
        name: 'USB',
        path: '',
        isActive: false,
        location: 'USB',
        locationId: 'fedcba9876543210',
        unavailable: 'The folder “USB” isn’t available.',
      },
    ],
    pickFolderForge,
    forgetFolderForge,
  } as never);
});

afterEach(() => useForgeStore.setState(original, true));

describe('FolderForgeControl', () => {
  it('lists each picked folder once, with how many Forges it holds or that it is unavailable', () => {
    render(<FolderForgeControl />);
    const folders = within(screen.getByRole('list', { name: 'Folders' })).getAllByRole('listitem');
    expect(folders).toHaveLength(2);
    expect(folders[0]).toHaveTextContent('Moldavite');
    expect(folders[0]).toHaveTextContent('2 Forges');
    expect(within(folders[1]).getByRole('alert')).toHaveTextContent('Not available');
  });

  // The open Forge gone from its folder keeps a row, and so do its siblings.
  it('names a Forge missing from its folder without hiding the folder', () => {
    useForgeStore.setState({
      forges: [
        {
          id: 'folder:0123456789abcdef/Work',
          name: 'Work',
          path: 'Work',
          isActive: true,
          location: 'Moldavite',
          locationId: '0123456789abcdef',
          unavailable:
            '“Work” is no longer in “Moldavite”. Put it back, or choose the folder again.',
        },
        {
          id: 'folder:0123456789abcdef/Personal',
          name: 'Personal',
          path: 'Personal',
          isActive: false,
          location: 'Moldavite',
          locationId: '0123456789abcdef',
        },
      ],
    });
    render(<FolderForgeControl />);
    const folder = within(screen.getByRole('list', { name: 'Folders' })).getByRole('listitem');
    expect(folder).toHaveTextContent('1 Forge');
    expect(within(folder).getByRole('alert')).toHaveTextContent('“Work” is no longer in');
    expect(within(folder).getByRole('button', { name: 'Choose again' })).toBeTruthy();
  });

  it('opens a folder, or names a new Forge before choosing where it goes', async () => {
    render(<FolderForgeControl />);
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Open folder…' })));
    expect(pickFolderForge).toHaveBeenCalledWith({ action: 'open' });

    fireEvent.click(screen.getByRole('button', { name: 'Create Forge in folder…' }));
    fireEvent.change(screen.getByRole('textbox', { name: 'Name of the new Forge' }), {
      target: { value: '  Field notes ' },
    });
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Choose folder…' })));
    expect(pickFolderForge).toHaveBeenLastCalledWith({ action: 'create', name: 'Field notes' });
  });

  it('chooses a folder again or forgets it, leaving its files alone', async () => {
    render(<FolderForgeControl />);
    const usb = screen.getAllByRole('listitem')[1];
    await act(async () =>
      fireEvent.click(within(usb).getByRole('button', { name: 'Choose again' }))
    );
    expect(pickFolderForge).toHaveBeenCalledWith({
      action: 'replace',
      location: 'fedcba9876543210',
    });
    await act(async () => fireEvent.click(within(usb).getByRole('button', { name: 'Remove' })));
    expect(forgetFolderForge).toHaveBeenCalledWith('fedcba9876543210');
  });

  it('shows why a pick failed', async () => {
    pickFolderForge.mockRejectedValueOnce(new Error('There’s no Forge in “Empty”.'));
    render(<FolderForgeControl />);
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Open folder…' })));
    const alerts = screen.getAllByRole('alert');
    expect(alerts[alerts.length - 1]).toHaveTextContent('There’s no Forge in “Empty”.');
  });
});
