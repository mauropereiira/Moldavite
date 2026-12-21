import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, render, renderHook, screen } from '@testing-library/react';
import { ContextMenuSurface } from './ContextMenuSurface';
import { NoteContextMenu } from './NoteContextMenu';
import { useSidebarContextMenu } from '@/hooks/useSidebarContextMenu';
import type { NoteFile } from '@/types';

const platform = vi.hoisted(() => ({ mobile: false }));
vi.mock('@/lib/platform', () => ({ isMobilePlatform: () => platform.mobile }));

afterEach(() => {
  platform.mobile = false;
});

function Menu({ onClose = vi.fn() }: { onClose?: () => void }) {
  return (
    <ContextMenuSurface position={{ x: 10, y: 10 }} onClose={onClose}>
      <button role="menuitem">Rename</button>
      <button role="menuitem" disabled>
        Lock
      </button>
      <button role="menuitem">Delete</button>
    </ContextMenuSurface>
  );
}

describe('ContextMenuSurface keyboard', () => {
  it('is a menu that takes focus on its first item as it opens', () => {
    render(<Menu />);

    expect(screen.getByRole('menu')).toBeInTheDocument();
    expect(screen.getByRole('menuitem', { name: 'Rename' })).toHaveFocus();
  });

  it('moves through its enabled items with the arrows, Home and End, wrapping at the ends', () => {
    render(<Menu />);
    const menu = screen.getByRole('menu');
    const rename = screen.getByRole('menuitem', { name: 'Rename' });
    const remove = screen.getByRole('menuitem', { name: 'Delete' });

    fireEvent.keyDown(menu, { key: 'ArrowDown' });
    expect(remove).toHaveFocus();
    fireEvent.keyDown(menu, { key: 'ArrowDown' });
    expect(rename).toHaveFocus();
    fireEvent.keyDown(menu, { key: 'ArrowUp' });
    expect(remove).toHaveFocus();
    fireEvent.keyDown(menu, { key: 'Home' });
    expect(rename).toHaveFocus();
    fireEvent.keyDown(menu, { key: 'End' });
    expect(remove).toHaveFocus();
  });

  it('closes on Escape without letting the key reach the surface underneath', () => {
    const onClose = vi.fn();
    const underneath = vi.fn();
    window.addEventListener('keydown', underneath);
    render(<Menu onClose={onClose} />);

    fireEvent.keyDown(screen.getByRole('menuitem', { name: 'Rename' }), { key: 'Escape' });

    expect(onClose).toHaveBeenCalledOnce();
    expect(underneath).not.toHaveBeenCalled();
    window.removeEventListener('keydown', underneath);
  });

  it('closes on Tab instead of leaving focus behind the menu', () => {
    const onClose = vi.fn();
    render(<Menu onClose={onClose} />);

    fireEvent.keyDown(screen.getByRole('menu'), { key: 'Tab' });

    expect(onClose).toHaveBeenCalledOnce();
  });

  it('gives focus back to the control that opened it', () => {
    render(<button>Note options</button>);
    const opener = screen.getByRole('button', { name: 'Note options' });
    opener.focus();
    const { unmount } = render(<Menu />);
    expect(opener).not.toHaveFocus();

    unmount();

    expect(opener).toHaveFocus();
  });

  it('leaves focus where it was on a phone, which would otherwise lose its keyboard', () => {
    platform.mobile = true;
    render(<input aria-label="Search" />);
    const field = screen.getByRole('textbox', { name: 'Search' });
    field.focus();

    render(<Menu />);

    expect(field).toHaveFocus();
  });
});

describe('NoteContextMenu', () => {
  it('offers every action as a menu item', () => {
    const note = {
      name: 'A.md',
      path: 'notes/A.md',
      isDaily: false,
      isWeekly: false,
      isLocked: false,
    };
    render(
      <NoteContextMenu
        {...({
          note: note as NoteFile,
          position: { x: 0, y: 0 },
          onClose: vi.fn(),
        } as unknown as React.ComponentProps<typeof NoteContextMenu>)}
      />
    );

    const menu = screen.getByRole('menu');
    expect(screen.getAllByRole('menuitem').length).toBeGreaterThan(3);
    expect(menu.querySelectorAll('button:not([role="menuitem"])')).toHaveLength(0);
    expect(screen.getAllByRole('separator').length).toBeGreaterThan(0);
  });
});

describe('useSidebarContextMenu', () => {
  const event = (clientX: number, clientY: number) =>
    ({
      clientX,
      clientY,
      preventDefault: vi.fn(),
      stopPropagation: vi.fn(),
      currentTarget: {
        getBoundingClientRect: () => ({ left: 240, bottom: 96 }),
      },
    }) as unknown as React.MouseEvent;
  const note = { name: 'A.md', path: 'notes/A.md' } as NoteFile;

  it('opens at the pointer for a right-click', () => {
    const { result } = renderHook(() => useSidebarContextMenu());
    act(() => result.current.noteMenu.open(note, event(300, 400)));
    expect(result.current.noteMenu.position).toEqual({ x: 300, y: 400 });
  });

  it('opens under the control for a click made from the keyboard, which reports 0,0', () => {
    const { result } = renderHook(() => useSidebarContextMenu());
    act(() => result.current.noteMenu.open(note, event(0, 0)));
    expect(result.current.noteMenu.position).toEqual({ x: 240, y: 96 });
  });
});
