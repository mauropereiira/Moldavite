import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import type { NoteFile } from '@/types';
import { RenameNoteModal } from './RenameNoteModal';
import { hasOpenDialog } from './DialogSurface';

const note: NoteFile = {
  name: 'Original title.md',
  path: 'notes/Original title.md',
  isDaily: false,
  isWeekly: false,
  isLocked: false,
};

describe('RenameNoteModal', () => {
  it('starts with the current title, validates, and submits with Enter', async () => {
    const user = userEvent.setup();
    const onRename = vi.fn().mockResolvedValue(undefined);
    render(<RenameNoteModal note={note} onRename={onRename} onClose={vi.fn()} />);

    const input = screen.getByRole('textbox', { name: 'Note title' });
    expect(input).toHaveValue('Original title');

    await user.clear(input);
    await user.type(input, 'bad/title');
    await user.click(screen.getByRole('button', { name: 'Rename' }));
    expect(screen.getByText('Title cannot contain / \\ : * ? " < > | [ ]')).toBeInTheDocument();
    expect(onRename).not.toHaveBeenCalled();

    await user.clear(input);
    await user.type(input, 'New title{Enter}');
    expect(onRename).toHaveBeenCalledWith(note, 'New title');
  });

  it('claims Escape as the dialog on top, so the Index under it stays open', () => {
    render(<RenameNoteModal note={note} onRename={vi.fn()} onClose={vi.fn()} />);

    expect(hasOpenDialog()).toBe(true);
  });

  it('cancels with Escape', async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    render(<RenameNoteModal note={note} onRename={vi.fn()} onClose={onClose} />);

    await user.keyboard('{Escape}');
    expect(onClose).toHaveBeenCalledOnce();
  });
});
