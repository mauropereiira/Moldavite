import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { Toast } from './Toast';

afterEach(() => {
  vi.useRealTimers();
});

describe('Toast actions', () => {
  it('stays until an action is chosen, then runs it and dismisses', () => {
    vi.useFakeTimers();
    const retry = vi.fn();
    const onDismiss = vi.fn();
    render(
      <Toast
        toast={{
          id: 'toast-1',
          type: 'error',
          message: "Couldn't save",
          duration: 4000,
          actions: [{ label: 'Retry', onClick: retry }],
        }}
        onDismiss={onDismiss}
      />
    );

    act(() => {
      vi.advanceTimersByTime(60_000);
    });
    expect(onDismiss).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole('button', { name: 'Retry' }));
    act(() => {
      vi.advanceTimersByTime(200);
    });
    expect(retry).toHaveBeenCalledOnce();
    expect(onDismiss).toHaveBeenCalledWith('toast-1');
  });
});

describe('Toast timing', () => {
  const error = {
    id: 'toast-2',
    type: 'error' as const,
    message: 'Failed to save',
    duration: 4000,
  };

  it('holds while the pointer is over it and starts its time again afterwards', () => {
    vi.useFakeTimers();
    const onDismiss = vi.fn();
    render(<Toast toast={error} onDismiss={onDismiss} />);
    const toast = screen.getByRole('alert');

    act(() => {
      vi.advanceTimersByTime(3000);
    });
    fireEvent.mouseEnter(toast);
    act(() => {
      vi.advanceTimersByTime(60_000);
    });
    expect(onDismiss).not.toHaveBeenCalled();

    fireEvent.mouseLeave(toast);
    act(() => {
      vi.advanceTimersByTime(3900);
    });
    expect(onDismiss).not.toHaveBeenCalled();
    act(() => {
      vi.advanceTimersByTime(400);
    });
    act(() => {
      vi.advanceTimersByTime(200);
    });
    expect(onDismiss).toHaveBeenCalledWith('toast-2');
  });

  it('holds while the keyboard is inside it', () => {
    vi.useFakeTimers();
    const onDismiss = vi.fn();
    render(<Toast toast={error} onDismiss={onDismiss} />);

    fireEvent.focus(screen.getByRole('button', { name: 'Dismiss' }));
    act(() => {
      vi.advanceTimersByTime(60_000);
    });
    act(() => {
      vi.advanceTimersByTime(1000);
    });

    expect(onDismiss).not.toHaveBeenCalled();
  });
});

describe('Toast held two ways at once', () => {
  const error = {
    id: 'toast-3',
    type: 'error' as const,
    message: 'Failed to save',
    duration: 4000,
  };
  const wait = (ms: number) =>
    act(() => {
      vi.advanceTimersByTime(ms);
    });

  it('stays while Dismiss has keyboard focus, even after the pointer leaves', () => {
    vi.useFakeTimers();
    const onDismiss = vi.fn();
    render(<Toast toast={error} onDismiss={onDismiss} />);
    const toast = screen.getByRole('alert');
    const dismiss = screen.getByRole('button', { name: 'Dismiss' });

    fireEvent.mouseEnter(toast);
    fireEvent.focus(dismiss);
    fireEvent.mouseLeave(toast);
    wait(60_000);
    wait(1000);
    expect(onDismiss).not.toHaveBeenCalled();

    fireEvent.blur(dismiss);
    wait(4000);
    wait(1000);
    expect(onDismiss).toHaveBeenCalledWith('toast-3');
  });

  it('stays while the pointer is over it, even after focus leaves', () => {
    vi.useFakeTimers();
    const onDismiss = vi.fn();
    render(<Toast toast={error} onDismiss={onDismiss} />);
    const toast = screen.getByRole('alert');
    const dismiss = screen.getByRole('button', { name: 'Dismiss' });

    fireEvent.focus(dismiss);
    fireEvent.mouseEnter(toast);
    fireEvent.blur(dismiss);
    wait(60_000);
    wait(1000);
    expect(onDismiss).not.toHaveBeenCalled();
  });
});

describe('Toast announcement', () => {
  it('interrupts for an error and waits its turn for a success', () => {
    const { rerender } = render(
      <Toast
        toast={{ id: 'a', type: 'error', message: 'Failed', duration: 4000 }}
        onDismiss={vi.fn()}
      />
    );
    expect(screen.getByRole('alert')).toHaveTextContent('Failed');

    rerender(
      <Toast
        toast={{ id: 'b', type: 'success', message: 'Saved', duration: 3000 }}
        onDismiss={vi.fn()}
      />
    );
    expect(screen.getByRole('status')).toHaveTextContent('Saved');
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('writes the message in ink, keeping the status colour for the bar and icon', () => {
    render(
      <Toast
        toast={{ id: 'a', type: 'warning', message: 'Careful', duration: 5000 }}
        onDismiss={vi.fn()}
      />
    );
    const toast = screen.getByRole('alert');
    expect(toast.style.color).toBe('var(--text-primary)');
    expect(toast.style.borderLeft).toContain('var(--warning)');
  });
});
