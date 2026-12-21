import { render, screen } from '@testing-library/react';
import { afterEach, expect, it } from 'vitest';
import { useNoteStore } from '@/stores/noteStore';
import { useSaveFailureStore } from '@/stores/saveFailureStore';
import type { Note } from '@/types';
import { SaveFailedBanner } from './SaveFailedBanner';

const note: Note = {
  id: 'notes/Plan.md',
  title: 'Plan',
  content: '',
  createdAt: new Date(0),
  updatedAt: new Date(0),
  isDaily: false,
  isWeekly: false,
};

afterEach(() => {
  useSaveFailureStore.setState({ failures: {} });
  useNoteStore.setState({ currentNote: null });
});

// A folder Forge's "isn't available" reason is a full sentence; it read "Forge.. Your".
it('ends a reason that is already a sentence with one full stop', () => {
  useNoteStore.setState({ currentNote: note });
  useSaveFailureStore.setState({
    failures: {
      [note.id]: 'The folder “Work” isn’t available. Choose it again, or open another Forge.',
    },
  });
  render(<SaveFailedBanner />);
  expect(screen.getByRole('status')).toHaveTextContent(
    "Couldn't save this note: The folder “Work” isn’t available. Choose it again, or open another Forge. Your changes are kept here until it saves."
  );
});

it('adds the full stop to a reason that has none', () => {
  useNoteStore.setState({ currentNote: note });
  useSaveFailureStore.setState({ failures: { [note.id]: 'Disk full' } });
  render(<SaveFailedBanner />);
  expect(screen.getByRole('status')).toHaveTextContent(
    "Couldn't save this note: Disk full. Your changes are kept here until it saves."
  );
});
