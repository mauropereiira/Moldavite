import { renderHook } from '@testing-library/react';
import { Editor } from '@tiptap/react';
import StarterKit from '@tiptap/starter-kit';
import { afterEach, expect, it, vi } from 'vitest';
import { useKeyboardOnTapOnly } from './useKeyboardOnTapOnly';

vi.mock('@/lib/platform', () => ({ isMobilePlatform: vi.fn(() => true) }));

// Dictation cannot run on the simulator or in jsdom. This replays what it
// does to the page: a `beforeinput`, the changed text, then an `input`. iOS
// sends `insertText` for each phrase and `insertReplacementText` when it
// revises one it has already written.
type TextNode = InstanceType<typeof window.Text>;
let editor: Editor;
afterEach(() => editor.destroy());

function readingNote(text: string): HTMLElement {
  const host = document.createElement('div');
  document.body.append(host);
  editor = new Editor({ element: host, extensions: [StarterKit], content: `<p>${text}</p>` });
  renderHook(() => useKeyboardOnTapOnly(editor));
  const note = editor.view.dom;
  const press = new Event('touchstart', { bubbles: true });
  Object.defineProperties(press, { touches: { value: [{ clientX: 10, clientY: 10 }] } });
  note.dispatchEvent(press);
  expect(note).toHaveAttribute('inputmode', 'none');
  return note;
}

function dictate(note: HTMLElement, inputType: string, write: (text: TextNode) => void): boolean {
  const before = new window.InputEvent('beforeinput', {
    bubbles: true,
    cancelable: true,
    inputType,
  });
  const allowed = note.dispatchEvent(before);
  const text = note.querySelector('p')?.firstChild;
  if (!(text instanceof window.Text)) throw new Error('no text to dictate into');
  write(text);
  note.dispatchEvent(new window.InputEvent('input', { bubbles: true, inputType }));
  // ProseMirror reads the change from its mutation observer.
  (editor.view as unknown as { domObserver: { flush(): void } }).domObserver.flush();
  return allowed;
}

it('lets dictated text into a note that was only being read, and stops holding the keyboard', () => {
  const note = readingNote('Hello');
  const allowed = dictate(note, 'insertText', (text) => text.appendData(' world'));
  expect(allowed).toBe(true);
  expect(editor.getText()).toBe('Hello world');
  expect(note).not.toHaveAttribute('inputmode');
});

it('takes a phrase dictation revises after writing it', () => {
  const note = readingNote('Hello word');
  const allowed = dictate(note, 'insertReplacementText', (text) => {
    text.data = 'Hello world';
  });
  expect(allowed).toBe(true);
  expect(editor.getText()).toBe('Hello world');
  expect(note).not.toHaveAttribute('inputmode');
});
