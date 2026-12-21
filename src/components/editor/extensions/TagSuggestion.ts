import { Extension } from '@tiptap/core';
import { PluginKey } from '@tiptap/pm/state';
import Suggestion, { SuggestionOptions } from '@tiptap/suggestion';

export const tagSuggestionPluginKey = new PluginKey('tagSuggestion');

/**
 * TipTap extension that provides autocomplete suggestions when typing # for tags.
 * Shows a dropdown of existing tags as the user types.
 */
export const TagSuggestion = Extension.create({
  name: 'tagSuggestion',

  addOptions() {
    return {
      suggestion: {
        char: '#',
        allowSpaces: false, // Tags don't have spaces
        startOfLine: false,
        // The start of a text block also matches: its prefix is empty.
        allowedPrefixes: [' ', '\n', '\t'],
        pluginKey: tagSuggestionPluginKey,
      } as Partial<SuggestionOptions>,
    };
  },

  addProseMirrorPlugins() {
    return [
      Suggestion({
        editor: this.editor,
        ...this.options.suggestion,
      }),
    ];
  },
});
