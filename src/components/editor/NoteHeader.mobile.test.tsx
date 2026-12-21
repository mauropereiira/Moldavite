import { fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { NoteHeader } from './NoteHeader';
import type { Note } from '@/types';

vi.mock('@/lib/platform', () => ({ isMobilePlatform: () => true }));

const note = {
  id: 'notes/long.md',
  title: 'An extraordinarily long note title that will not fit on one line',
  content: '',
  isDaily: false,
  isWeekly: false,
} as Note;

beforeEach(() => {
  vi.spyOn(document, 'hasFocus').mockReturnValue(true);
});
afterEach(() => {
  vi.restoreAllMocks();
});

it('wraps a long title on a phone instead of cutting it off', () => {
  render(<NoteHeader note={note} onRename={vi.fn()} />);
  const field = screen.getByLabelText('Note title');
  expect(field.tagName).toBe('TEXTAREA');
  expect(field).toHaveValue(note.title);
  expect(field.style.resize).toBe('none');
});

it('still renames on Return and never keeps a line break', async () => {
  const onRename = vi.fn().mockResolvedValue(undefined);
  render(<NoteHeader note={note} onRename={onRename} />);
  const field = screen.getByLabelText('Note title');
  fireEvent.change(field, { target: { value: 'Two\nlines' } });
  expect(field).toHaveValue('Two lines');
  await userEvent.type(field, '{Enter}');
  expect(onRename).toHaveBeenCalledWith('Two lines');
});
