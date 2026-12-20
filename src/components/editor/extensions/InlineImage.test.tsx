/** The inline image as drawn: inside its link, capped to the column, and its alt text if it cannot load. */

import { act, fireEvent, render, waitFor } from '@testing-library/react';
import { EditorContent, useEditor } from '@tiptap/react';
import { describe, expect, it, vi } from 'vitest';
import { createNoteExtensions } from '../noteExtensions';
import { noteContentToEditorHtml } from '@/lib/fileSystem';

vi.mock('@/lib/ipc', () => ({ safeInvoke: vi.fn(async () => '/forge') }));

function NoteEditor({ markdown }: { markdown: string }) {
  const editor = useEditor({
    extensions: createNoteExtensions(),
    content: noteContentToEditorHtml(markdown),
  });
  return <EditorContent editor={editor} />;
}

describe('an inline image in the editor', () => {
  it('sits inside its link, so a click is the editor link click', async () => {
    const { container } = render(
      <NoteEditor markdown="Build [![CI](https://img.example/ci.svg)](https://ci.example/run) ok" />
    );
    const image = await waitFor(() => {
      const found = container.querySelector('img');
      if (!found) throw new Error('not drawn yet');
      return found;
    });

    expect(image.closest('a[href]')?.getAttribute('href')).toBe('https://ci.example/run');
    expect(image.closest('p')?.textContent).toContain('Build');
    expect(image.style.maxWidth).toBe('100%');
    expect(image.getAttribute('draggable')).toBe('false');
  });

  it('shows its alt text when the picture cannot load', async () => {
    const { container } = render(
      <NoteEditor markdown="See ![Diagram](https://img.example/x.png) here" />
    );
    const image = await waitFor(() => {
      const found = container.querySelector('img');
      if (!found) throw new Error('not drawn yet');
      return found;
    });

    act(() => {
      fireEvent.error(image);
    });

    expect(container.querySelector('img')).toBeNull();
    expect(container.textContent).toContain('Diagram');
  });
});
