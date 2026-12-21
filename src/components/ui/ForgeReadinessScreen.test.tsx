import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { useForgeReadinessStore } from '@/lib/forgeReadiness';
import { useForgeStore } from '@/stores/forgeStore';
import { ForgeReadinessScreen } from './ForgeReadinessScreen';

afterEach(() =>
  useForgeReadinessStore.setState({ status: 'ready', message: null, locationId: null })
);

// It renders straight into #root, which has no height: without its own, the
// screen sat at the top of the window, under the iPhone's status bar.
it.each(['checking', 'unavailable'] as const)('fills the screen while %s', (status) => {
  useForgeReadinessStore.setState({ status, message: null });
  const { container } = render(<ForgeReadinessScreen />);
  const screenBox = container.firstElementChild as HTMLElement;
  expect(screenBox.style.height).toBe('100vh');
  if (status === 'unavailable') {
    expect(screen.getByRole('button', { name: 'Use local Forge' })).toBeInTheDocument();
  }
});

describe('a Forge in a folder from Files', () => {
  afterEach(() => {
    useForgeReadinessStore.setState({ status: 'ready', message: null, locationId: null });
    useForgeStore.setState({ pickFolderForge: original } as never);
  });
  const original = useForgeStore.getState().pickFolderForge;

  it('says the folder is unavailable and offers to choose it again or use another Forge', async () => {
    const pickFolderForge = vi.fn(async () => []);
    useForgeStore.setState({ pickFolderForge } as never);
    useForgeReadinessStore.setState({
      status: 'unavailable',
      message: 'The folder “Work” isn’t available.',
      locationId: '0123456789abcdef',
    });
    render(<ForgeReadinessScreen />);

    expect(
      screen.getByRole('heading', { name: "This Forge's folder isn't available" })
    ).toBeInTheDocument();
    expect(screen.getByText('The folder “Work” isn’t available.')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Try again' })).toBeNull();
    expect(screen.getByRole('button', { name: 'Use a Forge on this device' })).toBeInTheDocument();

    await act(async () =>
      fireEvent.click(screen.getByRole('button', { name: 'Choose the folder again' }))
    );
    expect(pickFolderForge).toHaveBeenCalledWith({
      action: 'replace',
      location: '0123456789abcdef',
    });
  });

  it('shows why choosing the folder again failed', async () => {
    useForgeStore.setState({
      pickFolderForge: vi.fn(async () => {
        throw new Error('“Notes” isn’t a Forge.');
      }),
    } as never);
    useForgeReadinessStore.setState({ status: 'unavailable', message: null, locationId: 'abc' });
    render(<ForgeReadinessScreen />);
    await act(async () =>
      fireEvent.click(screen.getByRole('button', { name: 'Choose the folder again' }))
    );
    expect(screen.getByRole('alert')).toHaveTextContent('isn’t a Forge');
  });
});
