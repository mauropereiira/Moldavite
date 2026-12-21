import { expect, it } from 'vitest';
import { holdKeyboardDown } from './keyboardDown';

it('keeps the keyboard down until the last holder lets go', () => {
  const note = document.createElement('div');
  holdKeyboardDown(note, 'image', true);
  holdKeyboardDown(note, 'reading', true);
  // An editor update with no image selected used to clear a reader's hold.
  holdKeyboardDown(note, 'image', false);
  expect(note).toHaveAttribute('inputmode', 'none');
  holdKeyboardDown(note, 'reading', false);
  expect(note).not.toHaveAttribute('inputmode');
  holdKeyboardDown(note, 'reading', false);
  expect(note).not.toHaveAttribute('inputmode');
});
