import { render, screen } from '@testing-library/react';
import { afterEach, expect, it } from 'vitest';
import { useForgeReadinessStore } from '@/lib/forgeReadiness';
import { ForgeReadinessScreen } from './ForgeReadinessScreen';

afterEach(() => useForgeReadinessStore.setState({ status: 'ready', message: null }));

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
