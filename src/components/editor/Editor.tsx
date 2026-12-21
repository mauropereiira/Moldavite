import { BannerAction } from './BannerAction';
import { isMobilePlatform } from '@/lib/platform';
import React, { useState, useEffect, useLayoutEffect, useRef, useCallback, useMemo } from 'react';
import { useShallow } from 'zustand/react/shallow';
import { format, isValid, parse } from 'date-fns';
import { useEditor, EditorContent } from '@tiptap/react';
import Placeholder from '@tiptap/extension-placeholder';
import { useCaretAboveKeyboard } from './useCaretAboveKeyboard';
import { createNoteExtensions } from './noteExtensions';
import { safeInvoke as invoke } from '@/lib/ipc';
import { noteNameToFilename, slugifyNoteName } from '@/lib/fileSystem';
import { hasOnlyEmptyParagraphs } from '@/lib/validation';
import { ReactRenderer } from '@tiptap/react';
import type { Editor as TiptapEditor, Range as TiptapRange } from '@tiptap/core';
import { EditorState } from '@tiptap/pm/state';
import {
  exitSuggestion,
  type SuggestionProps,
  type SuggestionKeyDownProps,
} from '@tiptap/suggestion';
import type { Instance } from 'tippy.js';

/**
 * Imperative handle every suggestion list (Tag, WikiLink, Slash) exposes
 * via `useImperativeHandle` — a single entry point for keydown forwarding.
 */
interface SuggestionListHandle {
  onKeyDown: (event: KeyboardEvent) => boolean;
}
import { EditorFooter } from './EditorFooter';
import { TabBar } from './TabBar';
import { SelectionToolbar } from './SelectionToolbar';
import { ImageToolbar } from './ImageToolbar';
import { EditorErrorBoundary } from './EditorErrorBoundary';
import {
  WikiLinkSuggestion,
  WikiLinkSuggestionList,
  TagSuggestion,
  TagSuggestionList,
  SlashCommands,
  SlashCommandList,
  filterCommands,
  pluginSlashItem,
} from './extensions';
import { usePluginCommandStore } from '@/stores/pluginCommandStore';
import { tagSuggestionPluginKey } from './extensions/TagSuggestion';
import {
  wikiLinkSuggestionAllowed,
  wikiLinkSuggestionPluginKey,
} from './extensions/WikiLinkSuggestion';
import { slashCommandsPluginKey } from './extensions/SlashCommands';
import { openSuggestionPopup, updateSuggestionPopup } from './extensions/suggestionPopup';
import type { TagItem, SlashCommandItem } from './extensions';
import { LinkModal } from './LinkModal';
import { applyLink, linkDialogValues } from './linkEditing';
import { ConfirmDialog } from '@/components/ui';
import { ImageModal } from './ImageModal';
import './extensions/wiki-links.css';
import './extensions/tags.css';
import type { NoteFile } from '@/types';
import {
  wikiLinkSuggestionItems,
  type WikiLinkSuggestionItem,
} from './extensions/WikiLinkSuggestionList';
import {
  useNoteStore,
  useOverlayStore,
  useSettingsStore,
  useThemeStore,
  useNoteColorsStore,
  useTagStore,
  useQuickSwitcherStore,
} from '@/stores';
import { isCurrentNoteViewOnly } from '@/stores/noteStore';
import { editorHandle } from '@/stores/editorHandleStore';
import { useAutoSave, useKeyboardShortcuts, useNotes, useTemplates, useTrash } from '@/hooks';
import { getNoteTint } from '@/components/ui/NoteColorPicker';
import { useToast } from '@/hooks/useToast';
import { markdownToHtml, processAndSaveImage } from '@/lib';
import { forgeImageSrcForSavedPath } from '@/lib/forgeImages';
import { noteDiskFilename } from '@/lib/leaveSave';
import { looksLikeMarkdown } from '@/lib/markdownPaste';
import { open as shellOpen } from '@tauri-apps/plugin-shell';
import { WelcomeEmptyState } from '@/components/ui/EmptyState';
import { EmptyNoteTemplatePicker } from '@/components/templates/EmptyNoteTemplatePicker';
import { TemplatePickerModal } from '@/components/templates/TemplatePickerModal';
import { BacklinksPanel } from '@/components/backlinks';
import { ExternalChangeBanner } from './ExternalChangeBanner';
import { DroppedFileBanner, LooseFileBanner } from './LooseFileBanner';
import { SaveFailedBanner } from './SaveFailedBanner';
import { isLooseNote } from '@/lib/looseId';
import { checkLooseNoteOnDisk } from '@/lib/looseFiles';
import { CloudNotePlaceholder } from './CloudNotePlaceholder';
import { NoteHeader } from './NoteHeader';
import { FullScreenToggle } from './FullScreenToggle';
import { useKeyboardOnTapOnly } from './useKeyboardOnTapOnly';
import { NoteCloseButton } from './NoteCloseButton';
import { WritingToolbar } from './WritingToolbar';

const MobileFormattingBar = React.lazy(() =>
  import('./MobileFormattingBar').then((module) => ({ default: module.MobileFormattingBar }))
);

/**
 * A text field outside the note holds the focus: the title a new note opens
 * on, or the stand-in holding the phone's keyboard for it. Clearing the
 * document selection then (TipTap's blur does, a frame later) leaves that
 * field focused with the keyboard up but unable to take a single character.
 */
function fieldOutsideNoteHasFocus(editor: TiptapEditor): boolean {
  const active = document.activeElement;
  return (
    (active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement) &&
    !editor.view.dom.contains(active)
  );
}

let cachedWikiNotes: NoteFile[] | null = null;
let cachedWikiNames = '';
let cachedWikiTargets = new Set<string>();

function wikiTargetsFor(notes: NoteFile[]): Set<string> {
  if (cachedWikiNotes !== notes) {
    const names = notes.map((note) => note.name).join('\0');
    if (names !== cachedWikiNames) {
      cachedWikiNames = names;
      const filenames = names ? names.split('\0') : [];
      cachedWikiTargets = new Set(filenames.flatMap((name) => [name, slugifyNoteName(name)]));
    }
    cachedWikiNotes = notes;
  }
  return cachedWikiTargets;
}

function wikiTargetExists(targets: Set<string>, target: string): boolean {
  return targets.has(target) || targets.has(slugifyNoteName(target));
}

export function Editor() {
  // The editor is the one surface that is *supposed* to re-render on every
  // keystroke — it reads and displays `currentNote.content` directly. Narrowed
  // to just the fields this component uses (via useShallow) so unrelated store
  // changes (recent notes, unlocked notes, ...) don't also trigger a re-render.
  const { currentNote, updateNoteContent, setSelectedDate, notes, closeTab } = useNoteStore(
    useShallow((state) => ({
      currentNote: state.currentNote,
      updateNoteContent: state.updateNoteContent,
      setSelectedDate: state.setSelectedDate,
      notes: state.notes,
      closeTab: state.closeTab,
    }))
  );
  const wikiTargets = useMemo(() => wikiTargetsFor(notes), [notes]);
  const currentNoteId = currentNote?.id;
  // The note wrapper below is keyed so a note switch remounts it (and replays
  // its entrance). A note renamed or moved under the reader keeps the key, or
  // the remount would detach the focused editor and drop their keystrokes.
  const [noteKey, setNoteKey] = useState<{ id: string; key: string } | null>(null);
  if (currentNote && noteKey?.id !== currentNote.id) {
    const readdressed = !!noteKey && currentNote.readdressedFrom === noteKey.id;
    setNoteKey({ id: currentNote.id, key: readdressed ? noteKey.key : currentNote.id });
  }
  const currentNoteContent = currentNote?.content;
  // A file outside the Forge: nothing that reads or writes the Forge by this
  // note's address (links, tags, templates, images, rename) applies to it.
  const isLoose = isLooseNote(currentNote);
  const {
    spellCheck,
    autoCapitalize,
    tagsEnabled,
    showNoteHeader,
    showTabBar,
    showEditorFooter,
    showBacklinksPanel,
    showWritingToolbar,
  } = useSettingsStore();
  const isViewOnly = useNoteStore(isCurrentNoteViewOnly);
  const hasPins = useQuickSwitcherStore((state) => state.pinnedNoteIds.length > 0);
  const { theme, setTheme } = useThemeStore();
  const { loadDailyNote, createNote, loadNote, renameNote, refresh: refreshNotes } = useNotes();
  const { trashNote } = useTrash();
  const { getTemplateContent } = useTemplates();
  const { getColor } = useNoteColorsStore();
  const { setSelectedTag } = useTagStore();
  const toast = useToast();
  const editorRef = useRef<TiptapEditor | null>(null);

  // The tag filters the Index, so the Index opens to show what it found; a
  // closed Index filtered out of sight looked like the tap did nothing.
  const handleTagClick = useCallback(
    (tag: string) => {
      setSelectedTag(tag);
      const { indexMode } = useSettingsStore.getState();
      if (indexMode === 'off') return;
      if (isMobilePlatform()) editorHandle.getEditor()?.commands.blur();
      useOverlayStore.getState().openIndex(indexMode === 'pinned');
    },
    [setSelectedTag]
  );

  const notePath = currentNote?.id ?? '';
  const noteColorId = getColor(notePath);
  const noteTint = getNoteTint(noteColorId);
  const [showDeleteConfirm, setShowDeleteConfirm] = useState(false);
  const [pendingLinkCreate, setPendingLinkCreate] = useState<{
    target: string;
    noteName: string;
    isDailyNote: boolean;
  } | null>(null);
  const [templatePickerDismissal, setTemplatePickerDismissal] = useState<{
    noteId?: string;
    content?: string;
  } | null>(null);
  if (
    templatePickerDismissal &&
    (templatePickerDismissal.noteId !== currentNoteId ||
      templatePickerDismissal.content !== currentNoteContent)
  ) {
    setTemplatePickerDismissal(null);
  }
  const showInlineTemplatePicker =
    !!currentNoteId && !templatePickerDismissal && hasOnlyEmptyParagraphs(currentNoteContent || '');
  const dismissInlineTemplatePicker = () =>
    setTemplatePickerDismissal({ noteId: currentNoteId, content: currentNoteContent });
  const [isLinkModalOpen, setIsLinkModalOpen] = useState(false);
  const [isImageModalOpen, setIsImageModalOpen] = useState(false);

  // `/image` in the slash menu opens this dialog rather than carrying its own
  // (broken) upload. An event keeps the extension free of a React dependency;
  // the extension runs inside ProseMirror, not the component tree.
  useEffect(() => {
    const open = () => {
      if (!isLooseNote(useNoteStore.getState().currentNote)) setIsImageModalOpen(true);
    };
    window.addEventListener('moldavite:open-image-dialog', open);
    return () => window.removeEventListener('moldavite:open-image-dialog', open);
  }, []);
  const [linkInitialValues, setLinkInitialValues] = useState({ url: '', text: '' });

  const isMountedRef = useRef(true);
  const scrollContainerRef = useRef<HTMLDivElement>(null);
  // Ref for image file handler (to break circular dependency with useEditor)
  const handleImageFileRef = useRef<((file: File) => Promise<void>) | null>(null);
  useEffect(() => {
    isMountedRef.current = true;
    return () => {
      isMountedRef.current = false;
    };
  }, []);

  const handleWikiLinkClick = useCallback(
    async (target: string, linkName: string) => {
      const currentNotes = useNoteStore.getState().notes;

      const isDailyNote = /^\d{4}-\d{2}-\d{2}\.md$/.test(target);

      let actualNote = currentNotes.find((n) => n.name === target);

      if (!actualNote) {
        const targetSlug = slugifyNoteName(target);
        actualNote = currentNotes.find((n) => slugifyNoteName(n.name) === targetSlug);
      }

      const noteExists = !!actualNote;

      if (noteExists && actualNote) {
        await loadNote(actualNote);
      } else if (isLooseNote(useNoteStore.getState().currentNote)) {
        toast.error(`No note named "${linkName || target}" in this Forge`);
      } else {
        // Note doesn't exist - ask to create it (in-app dialog, not window.confirm)
        const noteName = linkName || target.replace('.md', '').replace(/-/g, ' ');
        setPendingLinkCreate({ target, noteName, isDailyNote });
      }
    },
    [loadNote, toast]
  );

  const handleConfirmLinkCreate = useCallback(async () => {
    const pending = pendingLinkCreate;
    setPendingLinkCreate(null);
    if (!pending) return;
    const { target, noteName, isDailyNote } = pending;
    const stem = target.replace(/\.md$/, '');
    const date = parse(stem, 'yyyy-MM-dd', new Date());
    if (isDailyNote && isValid(date) && format(date, 'yyyy-MM-dd') === stem) {
      setSelectedDate(date);
      await loadDailyNote(date);
      return;
    }
    try {
      // Create the note; the backend returns the actual slugged filename.
      const createdFilename = await invoke<string>('create_note_from_link', { noteName });
      const filename = createdFilename || target;
      await refreshNotes();

      await loadNote({
        name: filename,
        path: `notes/${filename}`,
        isDaily: false,
        isWeekly: false,
        isLocked: false,
      });

      toast.success(`Created "${noteName}"`);
    } catch (error) {
      console.error('[Editor] Failed to create note from wiki link:', error);
      toast.error('Failed to create note');
    }
  }, [pendingLinkCreate, loadDailyNote, loadNote, refreshNotes, setSelectedDate, toast]);

  const createLinkedNote = async (noteName: string) => {
    try {
      await invoke<string>('create_note_from_link', { noteName });
      await refreshNotes();
      toast.success(`Created "${noteName}"`);
    } catch (error) {
      console.error('[Editor] Failed to create note from wiki link:', error);
      toast.error('Failed to create note');
    }
  };

  const handleCreateToday = () => {
    const today = new Date();
    setSelectedDate(today);
    loadDailyNote(today);
  };

  const handleCreateNote = async () => {
    await createNote('Untitled', null, { discardIfLeftEmpty: true });
  };

  const handleTemplateSelect = async (templateId: string) => {
    if (
      isCurrentNoteViewOnly(useNoteStore.getState()) ||
      isLooseNote(useNoteStore.getState().currentNote)
    )
      return;
    const noteId = useNoteStore.getState().currentNote?.id;
    if (!noteId) return;
    try {
      const markdownContent = await getTemplateContent(templateId);
      if (
        editor &&
        !editor.isDestroyed &&
        editorRef.current === editor &&
        useNoteStore.getState().currentNote?.id === noteId &&
        !isCurrentNoteViewOnly(useNoteStore.getState())
      ) {
        const htmlContent = markdownToHtml(markdownContent);
        editor.commands.setContent(htmlContent);
        dismissInlineTemplatePicker();
        toast.success('Template applied');
      }
    } catch (error) {
      console.error('[Editor] Failed to apply template:', error);
      toast.error('Failed to apply template');
    }
  };

  const handleDeleteClick = () => {
    setShowDeleteConfirm(true);
  };

  const handleDeleteConfirm = async () => {
    setShowDeleteConfirm(false);
    if (!currentNote) return;
    try {
      await trashNote(
        noteDiskFilename(currentNote),
        currentNote.isDaily || false,
        currentNote.isWeekly || false
      );
    } catch (error) {
      console.error('[Editor] Trash failed:', error);
    }
  };

  const handleDeleteCancel = () => {
    setShowDeleteConfirm(false);
  };

  const openExternalEditorLink = (event: MouseEvent): boolean => {
    if (!(event.target instanceof Element)) return false;
    const href = event.target.closest('a[href]')?.getAttribute('href');
    if (!href) return false;

    event.preventDefault();
    if (/^(https?|mailto):/i.test(href)) {
      const opening = isMobilePlatform()
        ? invoke('open_external_link', { url: href })
        : shellOpen(href);
      void opening.catch((error) => {
        console.error('[Editor] Failed to open external link:', error);
        toast.error('Failed to open link');
      });
    }
    return true;
  };

  const editor = useEditor(
    {
      extensions: [
        ...createNoteExtensions(tagsEnabled, {
          wikiLink: {
            onLinkClick: handleWikiLinkClick,
            noteExists: (target) =>
              wikiTargetExists(wikiTargetsFor(useNoteStore.getState().notes), target),
          },
          tagMark: { onTagClick: handleTagClick },
        }),
        Placeholder.configure({
          // The placeholder's empty-editor class follows `editor.isEmpty`,
          // which is still true beside a table of empty cells.
          placeholder: ({ editor: current }) =>
            current.state.doc.content.content.every((block) => block.type.name === 'paragraph')
              ? 'Start writing...'
              : '',
        }),
        ...(tagsEnabled
          ? [
              TagSuggestion.configure({
                suggestion: {
                  char: '#',
                  allowSpaces: false,
                  // Only start while the editor has focus. Once open, keep the
                  // plugin active until Escape or onBlur explicitly exits it.
                  // The list buttons preserve focus until their clicks insert.
                  allow: ({ editor, isActive }: { editor: TiptapEditor; isActive?: boolean }) =>
                    !isLooseNote(useNoteStore.getState().currentNote) &&
                    (isActive === true || editor.isFocused),
                  items: ({ query }: { query: string }) => {
                    const currentTags = useTagStore.getState().allTags;
                    const tagItems: TagItem[] = [];

                    currentTags.forEach((count, name) => {
                      if (name.toLowerCase().includes(query.toLowerCase())) {
                        tagItems.push({ name, count });
                      }
                    });

                    tagItems.sort((a, b) => {
                      if (b.count !== a.count) return b.count - a.count;
                      return a.name.localeCompare(b.name);
                    });

                    return tagItems.slice(0, 10);
                  },
                  render: () => {
                    let component: ReactRenderer | null = null;
                    let popup: Instance | null = null;

                    return {
                      onStart: (props: SuggestionProps<TagItem>) => {
                        try {
                          component = new ReactRenderer(TagSuggestionList, {
                            props,
                            editor: props.editor,
                          });

                          popup = openSuggestionPopup(component.element, props);
                        } catch (error) {
                          console.error('[TagSuggestion] onStart error:', error);
                        }
                      },

                      onUpdate(props: SuggestionProps<TagItem>) {
                        try {
                          component?.updateProps(props);

                          updateSuggestionPopup(popup, component?.element, props);
                        } catch (error) {
                          console.error('[TagSuggestion] onUpdate error:', error);
                        }
                      },

                      onKeyDown(props: SuggestionKeyDownProps) {
                        try {
                          return (
                            (component?.ref as SuggestionListHandle | null)?.onKeyDown(
                              props.event
                            ) || false
                          );
                        } catch (error) {
                          console.error('[TagSuggestion] onKeyDown error:', error);
                          return false;
                        }
                      },

                      onExit() {
                        try {
                          popup?.destroy();
                          if (component) {
                            component.destroy();
                          }
                        } catch (error) {
                          console.error('[TagSuggestion] onExit error:', error);
                        }
                        popup = null;
                        component = null;
                      },
                    };
                  },
                  command: ({
                    editor,
                    range,
                    props,
                  }: {
                    editor: TiptapEditor;
                    range: TiptapRange;
                    props: TagItem;
                  }) => {
                    const tag = props;
                    editor.chain().focus().deleteRange(range).insertContent(`#${tag.name} `).run();
                  },
                },
              }),
            ]
          : []),
        WikiLinkSuggestion.configure({
          suggestion: {
            // No `char` override here: the extension declares '[[' and matching
            // on a single '[' makes the query keep the second bracket
            // ("[Menta"), which can never match a note name.
            allowSpaces: true,
            allow: (props: Parameters<typeof wikiLinkSuggestionAllowed>[0]) =>
              !isLooseNote(useNoteStore.getState().currentNote) && wikiLinkSuggestionAllowed(props),
            items: ({ query }: { query: string }) =>
              wikiLinkSuggestionItems(useNoteStore.getState().notes, query),
            render: () => {
              let component: ReactRenderer | null = null;
              let popup: Instance | null = null;

              return {
                onStart: (props: SuggestionProps<WikiLinkSuggestionItem>) => {
                  try {
                    component = new ReactRenderer(WikiLinkSuggestionList, {
                      props,
                      editor: props.editor,
                    });

                    popup = openSuggestionPopup(component.element, props);
                  } catch (error) {
                    console.error('[WikiLinkSuggestion] onStart error:', error);
                  }
                },

                onUpdate(props: SuggestionProps<WikiLinkSuggestionItem>) {
                  try {
                    component?.updateProps(props);

                    updateSuggestionPopup(popup, component?.element, props);
                  } catch (error) {
                    console.error('[WikiLinkSuggestion] onUpdate error:', error);
                  }
                },

                onKeyDown(props: SuggestionKeyDownProps) {
                  try {
                    return (
                      (component?.ref as SuggestionListHandle | null)?.onKeyDown(props.event) ||
                      false
                    );
                  } catch (error) {
                    console.error('[WikiLinkSuggestion] onKeyDown error:', error);
                    return false;
                  }
                },

                onExit() {
                  try {
                    popup?.destroy();
                    if (component) {
                      component.destroy();
                    }
                  } catch (error) {
                    console.error('[WikiLinkSuggestion] onExit error:', error);
                  }
                  // Reset references so suggestion can trigger again
                  popup = null;
                  component = null;
                },
              };
            },
            command: ({
              editor,
              range,
              props,
            }: {
              editor: TiptapEditor;
              range: TiptapRange;
              props: WikiLinkSuggestionItem;
            }) => {
              if ('create' in props) {
                editor
                  .chain()
                  .focus()
                  .deleteRange(range)
                  .setWikiLink({
                    target: noteNameToFilename(props.create),
                    label: props.create,
                    exists: false,
                  })
                  .run();
                void createLinkedNote(props.create);
                return;
              }
              const note = props.note;
              const noteName = note.name.replace('.md', '');

              editor
                .chain()
                .focus()
                .deleteRange(range)
                .setWikiLink({
                  target: note.name,
                  label: noteName,
                })
                .run();
            },
          },
        }),
        SlashCommands.configure({
          suggestion: {
            char: '/',
            allowSpaces: false,
            startOfLine: true,
            // Match the tag and wiki-link lifecycle above.
            allow: ({ editor, isActive }: { editor: TiptapEditor; isActive?: boolean }) =>
              isActive === true || editor.isFocused,
            items: ({ query, editor }: { query: string; editor: TiptapEditor }) => {
              const q = query.toLowerCase();
              const pluginItems = usePluginCommandStore
                .getState()
                .commands.map(pluginSlashItem)
                .filter((i) => !q || i.title.toLowerCase().includes(q));
              return [...filterCommands(query, editor.isActive('table')), ...pluginItems];
            },
            render: () => {
              let component: ReactRenderer | null = null;
              let popup: Instance | null = null;

              return {
                onStart: (props: SuggestionProps<SlashCommandItem>) => {
                  try {
                    component = new ReactRenderer(SlashCommandList, {
                      props: {
                        ...props,
                        editor: props.editor,
                      },
                      editor: props.editor,
                    });

                    popup = openSuggestionPopup(component.element, props);
                  } catch (error) {
                    console.error('[SlashCommands] onStart error:', error);
                  }
                },

                onUpdate(props: SuggestionProps<SlashCommandItem>) {
                  try {
                    component?.updateProps({
                      ...props,
                      editor: props.editor,
                    });

                    updateSuggestionPopup(popup, component?.element, props);
                  } catch (error) {
                    console.error('[SlashCommands] onUpdate error:', error);
                  }
                },

                onKeyDown(props: SuggestionKeyDownProps) {
                  try {
                    return (
                      (component?.ref as SuggestionListHandle | null)?.onKeyDown(props.event) ||
                      false
                    );
                  } catch (error) {
                    console.error('[SlashCommands] onKeyDown error:', error);
                    return false;
                  }
                },

                onExit() {
                  try {
                    popup?.destroy();
                    if (component) {
                      component.destroy();
                    }
                  } catch (error) {
                    console.error('[SlashCommands] onExit error:', error);
                  }
                  popup = null;
                  component = null;
                },
              };
            },
            command: ({
              editor,
              range,
              props,
            }: {
              editor: TiptapEditor;
              range: TiptapRange;
              props: SlashCommandItem;
            }) => {
              const item = props;
              editor.chain().focus().deleteRange(range).run();
              item.command(editor);
            },
          },
        }),
      ],
      content: '',
      onUpdate: ({ editor }) => {
        try {
          const html = editor.getHTML();
          // Pass current note ID to prevent race conditions when switching notes
          const noteId = useNoteStore.getState().currentNote?.id;
          updateNoteContent(html, noteId);
        } catch (error) {
          console.error('[Editor] onUpdate error:', error);
        }
      },
      onBlur: ({ editor }) => {
        exitSuggestion(editor.view, tagSuggestionPluginKey);
        exitSuggestion(editor.view, wikiLinkSuggestionPluginKey);
        exitSuggestion(editor.view, slashCommandsPluginKey);
      },
      onDestroy: () => {
        // Clean up any pending operations when editor is destroyed
      },
      onSelectionUpdate: () => {
        // Wrap in try-catch to prevent crashes during selection
        try {
          // Selection update handling - no-op but catches errors
        } catch (error) {
          console.error('[Editor] Selection update error:', error);
        }
      },
      injectCSS: false,
      editorProps: {
        attributes: {
          class: 'focus:outline-none min-h-full',
        },
        handleClick: (_view, _position, event) => {
          return event.button === 0 && openExternalEditorLink(event);
        },
        handleDOMEvents: {
          auxclick: (_view, event) =>
            event instanceof MouseEvent && event.button === 1 && openExternalEditorLink(event),
        },
        handlePaste: (view, event) => {
          const clipboard = event.clipboardData;
          if (!clipboard) return false;

          const items = clipboard.items;
          let hasImage = false;

          // Images are claimed before the text/html check below. Copying a
          // picture from a browser puts both an image and its <img> markup on
          // the clipboard, and letting the markup win would embed a remote URL
          // instead of saving the file into the Forge.
          for (const item of items) {
            if (item.type.startsWith('image/')) {
              hasImage = true;
              event.preventDefault();
              const file = item.getAsFile();
              if (file && handleImageFileRef.current) {
                handleImageFileRef.current(file);
                return true;
              }
            }
          }
          // An image that produced no file is still an image paste. Falling
          // through would hand its text flavour to the Markdown branch.
          if (hasImage) return true;

          // Rich text is ProseMirror's job. This branch is only for clipboards
          // carrying plain text alone.
          if (clipboard.getData('text/html')) return false;

          const pasteEditor = editorRef.current;
          if (
            !pasteEditor ||
            pasteEditor.isDestroyed ||
            pasteEditor.isActive('codeBlock') ||
            pasteEditor.isActive('code') ||
            pasteEditor.isActive('table')
          ) {
            return false;
          }

          const text = clipboard.getData('text/plain');
          if (!looksLikeMarkdown(text)) return false;

          const html = markdownToHtml(text, {
            forgeImages: !isLooseNote(useNoteStore.getState().currentNote),
          });
          if (!html) return false;

          const { from, to } = view.state.selection;
          const inserted = pasteEditor.commands.insertContentAt({ from, to }, html, {
            updateSelection: true,
          });
          if (!inserted) return false;

          event.preventDefault();
          return true;
        },
        handleDrop: (_view, event) => {
          const files = event.dataTransfer?.files;
          if (!files || files.length === 0) return false;

          const file = files[0];
          if (file.type.startsWith('image/')) {
            event.preventDefault();
            if (handleImageFileRef.current) {
              handleImageFileRef.current(file);
            }
            return true;
          }
          return false;
        },
      },
    },
    [tagsEnabled]
  );
  useLayoutEffect(() => {
    editorRef.current = editor;
  }, [editor]);
  useCaretAboveKeyboard(editor);
  useKeyboardOnTapOnly(editor);

  useEffect(() => {
    if (editor && !editor.isDestroyed) editor.setEditable(!isViewOnly, false);
  }, [editor, isViewOnly]);

  // TipTap reads editorProps.attributes only when the editor is built.
  useEffect(() => {
    if (!editor || editor.isDestroyed) return;
    editor.view.dom.setAttribute('spellcheck', spellCheck ? 'true' : 'false');
    editor.view.dom.setAttribute('autocapitalize', autoCapitalize ? 'sentences' : 'off');
  }, [editor, spellCheck, autoCapitalize]);

  const handleImageFile = useCallback(
    async (file: File) => {
      if (isLooseNote(useNoteStore.getState().currentNote)) {
        toast.error("Images can't be added to a file outside the Forge");
        return;
      }
      const validTypes = ['image/png', 'image/jpeg', 'image/gif', 'image/webp', 'image/svg+xml'];
      if (!validTypes.includes(file.type)) {
        toast.error('Unsupported image format');
        return;
      }

      const maxSize = 10 * 1024 * 1024;
      if (file.size > maxSize) {
        toast.error('Image must be smaller than 10MB');
        return;
      }

      const noteId = useNoteStore.getState().currentNote?.id;
      if (!noteId || isCurrentNoteViewOnly(useNoteStore.getState())) return;
      try {
        const savedPath = await processAndSaveImage(file);

        if (
          editor &&
          !editor.isDestroyed &&
          editorRef.current === editor &&
          useNoteStore.getState().currentNote?.id === noteId &&
          !isCurrentNoteViewOnly(useNoteStore.getState())
        ) {
          editor
            .chain()
            .focus()
            .setImage({ src: forgeImageSrcForSavedPath(savedPath) })
            .run();
          toast.success('Image added');
        }
      } catch (err) {
        toast.error(`Failed to upload image: ${err}`);
      }
    },
    [editor, toast]
  );

  useLayoutEffect(() => {
    handleImageFileRef.current = handleImageFile;
  }, [handleImageFile]);

  // Publish the live editor instance so plugins can insert at the cursor.
  React.useEffect(() => {
    editorHandle.setEditor(editor);
    return () => editorHandle.setEditor(null);
  }, [editor]);

  // Identity of the last content application, so an external reload can be
  // told apart from a note switch. Both run through the effect below, but only
  // a switch should jump to the top and drop the cursor.
  const lastAppliedRef = React.useRef<{
    editor: TiptapEditor | null;
    noteId: string | null;
    externalRev: number | undefined;
  }>({ editor: null, noteId: null, externalRev: undefined });

  React.useEffect(() => {
    const note = useNoteStore.getState().currentNote;

    if (!editor || editor.isDestroyed) {
      return;
    }

    if (!isMountedRef.current) {
      return;
    }

    const previous = lastAppliedRef.current;
    // The reader keeps their place unless they actually moved to a different
    // note. Two things reach here without being a switch: an external reload,
    // where an agent or sync tool rewrote the file while it sat open, and an
    // editor rebuild, where TipTap is recreated because a setting in its
    // dependency list changed. Both leave the reader on the same note, so
    // neither should throw them back to the top.
    const isReaddressedNote =
      !!note && previous.noteId !== null && note.readdressedFrom === previous.noteId;
    const isSameNote =
      !!note &&
      previous.noteId !== null &&
      (previous.noteId === currentNoteId || isReaddressedNote);
    // Selection can only be carried when the same editor instance survives an
    // external reload or path change. A rebuilt instance has no old selection.
    const preserveEditorState = isSameNote && previous.editor === editor;
    lastAppliedRef.current = {
      editor,
      noteId: currentNoteId ?? null,
      externalRev: note?.externalRev,
    };
    if (isReaddressedNote && currentNoteId) {
      useNoteStore.getState().acknowledgeNoteReaddress(currentNoteId);
    }

    try {
      if (note) {
        // Use a microtask to ensure React has finished its commit phase
        queueMicrotask(() => {
          try {
            if (isMountedRef.current && editor && !editor.isDestroyed) {
              // An external reload swaps the body out from under whoever is
              // reading it, so hold their scroll position and cursor. A note
              // switch keeps the original behaviour: top of the note, no
              // selection carried over from the previous one.
              const scrollTop = isSameNote ? (scrollContainerRef.current?.scrollTop ?? 0) : 0;
              const selection = preserveEditorState
                ? { from: editor.state.selection.from, to: editor.state.selection.to }
                : null;
              const keepFocus = preserveEditorState && editor.isFocused;

              // emitUpdate:false because TipTap v3 defaults it to true, which
              // made merely *opening* a note fire onUpdate -> autosave and
              // rewrite the file with whatever the schema could model. Anything
              // it cannot represent (Markdown tables, say) was flattened on
              // disk without the user typing a thing.
              // A load must leave nothing to undo, or ⌘Z puts the previous
              // body into this note for autosave to write (or empties a daily
              // note, which deletes it): a fresh state clears the history.
              editor.view.updateState(
                EditorState.create({ doc: editor.state.doc, plugins: editor.state.plugins })
              );
              editor
                .chain()
                .setMeta('addToHistory', false)
                .setContent(note.content || '', { emitUpdate: false })
                .run();
              if (selection) {
                // setTextSelection clamps out-of-range positions itself, which
                // matters when the external edit shortened the note.
                editor.commands.setTextSelection(selection);
              }
              // A rename or move leaves the reader where they were, focus included.
              if (!keepFocus && !isReaddressedNote && !fieldOutsideNoteHasFocus(editor)) {
                const isNoteSwitch = previous.noteId !== null && previous.noteId !== currentNoteId;
                if (isNoteSwitch) {
                  // The note-keyed animation wrapper remounts EditorContent.
                  // Let TipTap attach its existing view to that new node before
                  // clearing focus, otherwise the attachment can restore the
                  // previous note's focused selection after blur has run.
                  requestAnimationFrame(() => {
                    if (!isMountedRef.current || !editor || editor.isDestroyed) return;
                    if (fieldOutsideNoteHasFocus(editor)) return;
                    editor.commands.blur();
                    requestAnimationFrame(() => {
                      if (!isMountedRef.current || !editor || editor.isDestroyed) return;
                      if (fieldOutsideNoteHasFocus(editor)) return;
                      // Moving a focused ProseMirror DOM node between keyed
                      // wrappers can detach it without a native blur event.
                      // Reconcile TipTap's focus state after its blur command.
                      if (editor.isFocused) {
                        editor.view.dom.dispatchEvent(new FocusEvent('blur'));
                      }
                      window.getSelection()?.removeAllRanges();
                    });
                  });
                } else {
                  editor.commands.blur();
                }
              }
              if (scrollContainerRef.current) {
                scrollContainerRef.current.scrollTop = scrollTop;
              }
            }
          } catch (error) {
            console.error('[Editor] setContent error:', error);
          }
        });
      } else {
        queueMicrotask(() => {
          try {
            if (isMountedRef.current && editor && !editor.isDestroyed) {
              editor.commands.clearContent();
            }
          } catch (error) {
            console.error('[Editor] clearContent error:', error);
          }
        });
      }
    } catch (error) {
      console.error('[Editor] Content update error:', error);
    }
  }, [editor, currentNoteId, currentNote?.externalRev]);

  // Resolve wiki-link existence once the note is loaded so stale links render
  // with the `wiki-link-missing` style and live ones with `wiki-link-exists`.
  useEffect(() => {
    if (!editor || editor.isDestroyed) return;
    if (!currentNoteId) return;

    const raf = requestAnimationFrame(() => {
      if (!isMountedRef.current || !editor || editor.isDestroyed) return;

      const updates: Array<{ pos: number; exists: string }> = [];
      editor.state.doc.descendants((node, pos) => {
        if (node.type.name !== 'wikiLink') return;
        const target = (node.attrs['data-target'] || '') as string;
        if (!target) return;
        const nextExists = wikiTargetExists(wikiTargets, target) ? 'true' : 'false';
        if (node.attrs['data-exists'] !== nextExists) {
          updates.push({ pos, exists: nextExists });
        }
      });

      if (updates.length === 0) return;

      const { tr } = editor.state;
      for (const { pos, exists } of updates) {
        const node = editor.state.doc.nodeAt(pos);
        if (!node) continue;
        tr.setNodeMarkup(pos, undefined, { ...node.attrs, 'data-exists': exists });
      }
      // Mark the transaction as an internal metadata change so it doesn't
      // trigger onUpdate -> autosave churn. `addToHistory` only keeps it out of
      // the undo stack — `preventUpdate` is the one that actually suppresses
      // onUpdate, and without it every note with a wiki link autosaved on open.
      tr.setMeta('addToHistory', false);
      tr.setMeta('preventUpdate', true);
      editor.view.dispatch(tr);
    });

    return () => cancelAnimationFrame(raf);
  }, [editor, currentNoteId, wikiTargets]);

  useAutoSave();

  useEffect(() => {
    const check = () => {
      const note = useNoteStore.getState().currentNote;
      if (note && isLooseNote(note)) void checkLooseNoteOnDisk(note);
    };
    if (!isLoose) return;
    check();
    const onVisible = () => {
      if (document.visibilityState === 'visible') check();
    };
    window.addEventListener('focus', check);
    document.addEventListener('visibilitychange', onVisible);
    return () => {
      window.removeEventListener('focus', check);
      document.removeEventListener('visibilitychange', onVisible);
    };
  }, [currentNoteId, isLoose]);

  const handleInsertLink = useCallback(() => {
    if (!editor) return;

    setLinkInitialValues(linkDialogValues(editor));
    setIsLinkModalOpen(true);
  }, [editor]);

  const handleLinkInsert = useCallback(
    (url: string, text?: string) => {
      if (!editor) return;
      applyLink(editor, url, text);
    },
    [editor]
  );

  const handleImageInsert = useCallback(
    (url: string, alt?: string) => {
      if (!editor) return;
      editor.chain().focus().setImage({ src: url, alt }).run();
    },
    [editor]
  );

  const {
    showTemplatePicker: showShortcutTemplatePicker,
    handleTemplateSelect: handleShortcutTemplateSelect,
    handleTemplatePickerClose: handleShortcutTemplatePickerClose,
    openTemplatePicker,
  } = useKeyboardShortcuts({
    editor,
    // These were stubs reading "will be handled by parent". No parent ever did,
    // and `onNewNote?.()` on an empty function fails silently, so ⌘N and ⌘⇧L
    // did nothing at all — including on the welcome screen, which advertises
    // ⌘N under the wordmark. Both handlers were in scope the whole time:
    // `handleCreateNote` is what the New note button already calls, and the
    // theme cycle matches the Quick Switcher's light → dark → system.
    onNewNote: () => void handleCreateNote(),
    onToggleTheme: () =>
      setTheme(theme === 'light' ? 'dark' : theme === 'dark' ? 'system' : 'light'),
    onInsertLink: handleInsertLink,
  });

  // Pins stay reachable with the tab bar off, and from the welcome screen.
  const tabBar = (showTabBar || hasPins) && <TabBar />;

  if (!currentNote) {
    return (
      <div className="editor-welcome flex flex-col h-full">
        {tabBar}
        <div className="flex-1 flex items-center justify-center min-h-0">
          <WelcomeEmptyState onCreateToday={handleCreateToday} onCreateNote={handleCreateNote} />
        </div>
      </div>
    );
  }

  const isCloudPlaceholder = !!currentNote.cloudPending;
  const showTemplatePrompt =
    showInlineTemplatePicker && !isCloudPlaceholder && !isViewOnly && !isLoose;
  const deleteName = isLoose
    ? currentNote.title
    : noteDiskFilename(currentNote).replace(/\.md$/, '').split('/').pop();
  const looseReason = currentNote.loose?.viewOnlyReason;

  return (
    <div className="editor-root flex flex-col h-full">
      {showDeleteConfirm && (
        <ConfirmDialog
          title="Delete note"
          message={`Delete "${deleteName}"? It will be moved to trash for 7 days.`}
          confirmLabel="Delete"
          danger
          onConfirm={handleDeleteConfirm}
          onCancel={handleDeleteCancel}
        />
      )}

      {/* Wiki-link note creation */}
      {pendingLinkCreate && (
        <ConfirmDialog
          title="Create Note"
          message={`Note "${pendingLinkCreate.noteName}" doesn't exist. Create it?`}
          confirmLabel="Create"
          onConfirm={handleConfirmLinkCreate}
          onCancel={() => setPendingLinkCreate(null)}
        />
      )}

      <FullScreenToggle />
      {tabBar}

      <ExternalChangeBanner />
      <LooseFileBanner />
      <DroppedFileBanner />
      <SaveFailedBanner />

      {/* Editor */}
      <div
        ref={scrollContainerRef}
        className={`flex-1 overflow-y-auto editor-paper relative transition-colors duration-200 ${noteTint?.className ?? ''}`}
        style={noteTint?.style ?? { backgroundColor: 'var(--bg-editor)' }}
        data-template-prompt={showTemplatePrompt ? '' : undefined}
      >
        {/* Pin and close the open note. A zero-height sticky row so they stay
            in the corner while the note scrolls and cost no layout space,
            with the buttons absolutely positioned inside it: a flex child of
            a zero-height row collapses to its padding box. */}
        <div
          className="editor-paper-close-rail"
          style={{ position: 'sticky', top: 0, height: 0, zIndex: 12, pointerEvents: 'none' }}
        >
          <NoteCloseButton
            noteId={currentNote.id}
            onClose={() => closeTab(currentNote.id)}
            title={currentNote.title}
          />
        </div>

        <EditorErrorBoundary resetKey={currentNote?.id}>
          {showNoteHeader && (
            <NoteHeader
              note={currentNote}
              // After a rename the body is remounted under the note's new id,
              // so the caret moves once that has rendered.
              onSubmit={() => requestAnimationFrame(() => editor?.commands.focus('start'))}
              // The rename command addresses the file on disk, so resolve the
              // note's own entry rather than handing it the open buffer — the
              // display title and the filename are allowed to diverge, and the
              // filename is the one that decides where we write.
              // A locked note's ciphertext is bound to its path, so it cannot
              // be renamed while it is only open for viewing.
              onRename={
                isViewOnly || isLoose
                  ? undefined
                  : async (title) => {
                      const file = notes.find((n) => n.path === currentNote?.id);
                      if (file) await renameNote(file, title);
                    }
              }
            />
          )}
          {isViewOnly && !isLoose && (
            <p className="note-view-only" role="status">
              <span>View only · Remove the lock to edit</span>
            </p>
          )}
          {isViewOnly && isLoose && (
            <div className="note-view-only">
              <span role="status">
                {looseReason === 'permissions'
                  ? 'View only · This file cannot be saved here'
                  : looseReason === 'lossy'
                    ? 'View only · Editing would rewrite parts of this file'
                    : 'View only'}
              </span>
              {looseReason === 'lossy' && currentNote.loose && (
                <>
                  <span>{' · '}</span>
                  <BannerAction
                    type="button"
                    onClick={() =>
                      currentNote.loose &&
                      useNoteStore
                        .getState()
                        .updateLooseInfo(currentNote.id, { ...currentNote.loose, editAnyway: true })
                    }
                  >
                    Edit anyway
                  </BannerAction>
                </>
              )}
            </div>
          )}
          {isCloudPlaceholder ? (
            <CloudNotePlaceholder note={currentNote} />
          ) : (
            <div
              key={noteKey?.id === currentNote.id ? noteKey.key : currentNote.id}
              className="h-full note-switch-enter"
            >
              <EditorContent editor={editor} className="h-full" />
            </div>
          )}
          {/* Selection Toolbar (Bubble Menu) - inside error boundary */}
          {!isCloudPlaceholder &&
            !isViewOnly &&
            !isMobilePlatform() &&
            editor &&
            !editor.isDestroyed && (
              <SelectionToolbar editor={editor} onInsertLink={handleInsertLink} />
            )}
          {!isCloudPlaceholder &&
            !isViewOnly &&
            showWritingToolbar &&
            !isMobilePlatform() &&
            editor &&
            !editor.isDestroyed && (
              <WritingToolbar editor={editor} onInsertLink={handleInsertLink} />
            )}
          {/* On a phone the formatting row carries the image actions instead. */}
          {!isCloudPlaceholder &&
            !isViewOnly &&
            !isMobilePlatform() &&
            editor &&
            !editor.isDestroyed && <ImageToolbar editor={editor} />}
        </EditorErrorBoundary>

        {/* Inline template picker for empty notes.
            z-10 keeps it above the editor content but below modals/popovers
            (which use z-[9999]). Previously z-50 caused it to paint over
            Settings / Trash / other floating UI. */}
        {showTemplatePrompt && (
          <div
            className="absolute inset-0 flex items-center justify-center z-10"
            onDragOver={(e) => e.preventDefault()}
            onDrop={(e) => {
              e.preventDefault();
              e.stopPropagation();
            }}
          >
            {/* Clickable overlay to dismiss picker and focus editor */}
            <div
              className="absolute inset-0 bg-transparent cursor-text"
              onClick={() => {
                dismissInlineTemplatePicker();
                editor?.commands.focus();
              }}
            />
            <div className="relative z-10">
              <EmptyNoteTemplatePicker
                onSelectTemplate={handleTemplateSelect}
                onOpenAllTemplates={openTemplatePicker}
              />
            </div>
          </div>
        )}
      </div>

      {/* Backlinks panel sits below the editor scroll area, above the footer. */}
      {showBacklinksPanel && <BacklinksPanel />}

      {/* Footer with the note's actions and word count */}
      {showEditorFooter && !isCloudPlaceholder && (
        <EditorFooter
          editor={editor}
          onDelete={handleDeleteClick}
          readOnly={isViewOnly}
          onRenameNote={renameNote}
        />
      )}

      {!isCloudPlaceholder &&
        !isViewOnly &&
        isMobilePlatform() &&
        editor &&
        !editor.isDestroyed && (
          <React.Suspense fallback={null}>
            <MobileFormattingBar
              editor={editor}
              noteId={currentNote?.id}
              onInsertLink={handleInsertLink}
              onInsertImage={() => setIsImageModalOpen(true)}
            />
          </React.Suspense>
        )}

      {/* Template Picker Modal (Cmd+Shift+T shortcut) */}
      <TemplatePickerModal
        isOpen={showShortcutTemplatePicker}
        onClose={handleShortcutTemplatePickerClose}
        onSelect={handleShortcutTemplateSelect}
        title="Choose a template"
      />

      {/* Link and Image Modals */}
      <LinkModal
        isOpen={isLinkModalOpen}
        onClose={() => setIsLinkModalOpen(false)}
        onInsert={handleLinkInsert}
        initialUrl={linkInitialValues.url}
        initialText={linkInitialValues.text}
      />
      <ImageModal
        isOpen={isImageModalOpen}
        onClose={() => setIsImageModalOpen(false)}
        onInsert={handleImageInsert}
      />
    </div>
  );
}
