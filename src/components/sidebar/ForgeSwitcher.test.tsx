import { fireEvent, render, screen, within } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { ForgeSwitcher } from './ForgeSwitcher';
import { useForgeStore } from '@/stores';
import { isMobilePlatform } from '@/lib/platform';

vi.mock('@/lib/platform', async (original) => ({
  ...(await original<typeof import('@/lib/platform')>()),
  isMobilePlatform: vi.fn(() => false),
}));

vi.mock('@/hooks/useToast', () => ({
  useToast: () => ({ success: vi.fn(), error: vi.fn() }),
}));

describe('ForgeSwitcher', () => {
  beforeEach(() => {
    useForgeStore.setState({ forges: [], active: 'Default', loading: false } as never);
  });

  // The caret used to sit at the far right of a full-width button. "Far right"
  // is the width of whatever hosts the sidebar, and in the Index overlay that
  // is the entire window — so it landed on top of the overlay's close button.
  // Keeping it beside the name is what makes that impossible, and it reads as
  // an affordance on the name rather than a glyph in a corner owning nothing.
  it('keeps the caret beside the Forge name, not pushed to the far edge', () => {
    render(<ForgeSwitcher onManage={() => {}} />);

    const trigger = screen.getByRole('button', { name: /Default/ });
    expect(trigger.className).not.toContain('justify-between');

    const label = screen.getByText('Default');
    const caret = trigger.querySelector('.forge-switcher-caret');
    // Siblings under the same span, so no amount of available width can
    // separate them.
    expect(caret?.parentElement).toBe(label.parentElement);
  });

  // The name alone did not say what it was or that it opens a list.
  it('labels the name as the Forge and lists the Forges when pressed', () => {
    useForgeStore.setState({
      forges: [
        { id: 'Default', name: 'Default', path: '/f/Default', isActive: true, isSynced: false },
        { id: 'Work', name: 'Work', path: '/f/Work', isActive: false, isSynced: false },
      ],
    } as never);
    render(<ForgeSwitcher onManage={() => {}} />);

    const trigger = screen.getByRole('button', { name: 'Forge: Default. Switch Forge' });
    expect(trigger).toHaveTextContent('Forge');
    fireEvent.click(trigger);
    expect(trigger).toHaveAttribute('aria-expanded', 'true');
    const list = screen.getByRole('listbox', { name: 'Forges' });
    expect(within(list).getByRole('option', { name: /Default/ })).toHaveAttribute(
      'aria-selected',
      'true'
    );
    expect(within(list).getByRole('option', { name: /Work/ })).toBeInTheDocument();
  });

  it('still announces itself as the Forge picker', () => {
    render(<ForgeSwitcher onManage={() => {}} />);
    const trigger = screen.getByRole('button', { name: /Default/ });
    expect(trigger).toHaveAttribute('aria-haspopup', 'listbox');
    expect(trigger).toHaveAttribute('title', 'Switch Forge');
  });

  describe('Forges in folders from Files', () => {
    const folderForges = [
      { id: 'Default', name: 'Default', path: '/f/Default', isActive: true },
      {
        id: 'folder:0123456789abcdef/Work',
        name: 'Work',
        path: '/dropbox/Moldavite/Work',
        isActive: false,
        location: 'Moldavite',
        locationId: '0123456789abcdef',
      },
      {
        id: 'folder:fedcba9876543210',
        name: 'USB notes',
        path: '',
        isActive: false,
        location: 'USB notes',
        locationId: 'fedcba9876543210',
        unavailable: 'The folder isn’t available.',
      },
    ];

    it('names the folder a Forge lives in and marks one that is unavailable', () => {
      useForgeStore.setState({ forges: folderForges } as never);
      render(<ForgeSwitcher onManage={() => {}} />);
      fireEvent.click(screen.getByRole('button', { name: /Switch Forge/ }));
      const list = screen.getByRole('listbox', { name: 'Forges' });
      expect(within(list).getByRole('option', { name: /Work · Moldavite/ })).toBeInTheDocument();
      expect(
        within(list).getByRole('option', { name: /USB notes · not available/ })
      ).toBeInTheDocument();
    });

    it('opens or creates a Forge in a folder on a phone', () => {
      vi.mocked(isMobilePlatform).mockReturnValue(true);
      const pickFolderForge = vi.fn(async () => []);
      useForgeStore.setState({ forges: folderForges, pickFolderForge } as never);
      render(<ForgeSwitcher onManage={() => {}} />);
      fireEvent.click(screen.getByRole('button', { name: /Switch Forge/ }));

      fireEvent.click(screen.getByRole('button', { name: 'Open folder…' }));
      expect(pickFolderForge).toHaveBeenCalledWith({ action: 'open' });

      fireEvent.click(screen.getByRole('button', { name: /Switch Forge/ }));
      fireEvent.click(screen.getByRole('button', { name: 'Create Forge in folder…' }));
      fireEvent.change(screen.getByPlaceholderText('Forge name'), {
        target: { value: 'Field notes' },
      });
      fireEvent.click(screen.getByRole('button', { name: 'Choose folder…' }));
      expect(pickFolderForge).toHaveBeenCalledWith({ action: 'create', name: 'Field notes' });
      vi.mocked(isMobilePlatform).mockReturnValue(false);
    });

    it('offers no folder picking on a computer', () => {
      useForgeStore.setState({ forges: folderForges } as never);
      render(<ForgeSwitcher onManage={() => {}} />);
      fireEvent.click(screen.getByRole('button', { name: /Switch Forge/ }));
      expect(screen.queryByRole('button', { name: 'Open folder…' })).toBeNull();
    });
  });
});
