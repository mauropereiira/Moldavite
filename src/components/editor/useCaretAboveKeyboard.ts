import { useEffect } from 'react';
import type { Editor } from '@tiptap/react';
import { isMobilePlatform } from '@/lib/platform';

/**
 * Scrolls the caret back into view when the iOS keyboard shrinks the shell.
 *
 * `useVisualViewportHeight` undoes WebKit's own reveal (it scrolls the page,
 * which drags the shell under the status bar), so a tap in the lower half of a
 * note left the caret behind the keys until the first character was typed.
 * The transaction changes no content, so nothing is saved by it.
 */
export function useCaretAboveKeyboard(editor: Editor | null): void {
  useEffect(() => {
    const viewport = window.visualViewport;
    if (!editor || !viewport || !isMobilePlatform()) return;
    let frame = 0;
    let height = viewport.height;
    const reveal = () => {
      const shrank = viewport.height < height - 1;
      height = viewport.height;
      if (!shrank) return;
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        if (!editor.isDestroyed && editor.isFocused) editor.commands.scrollIntoView();
      });
    };
    viewport.addEventListener('resize', reveal);
    return () => {
      cancelAnimationFrame(frame);
      viewport.removeEventListener('resize', reveal);
    };
  }, [editor]);
}
