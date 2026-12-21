import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import type { DependencyList } from 'react';
import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Editor as TiptapEditor } from '@tiptap/core';
import type { Note } from '@/types';
import * as fileSystem from '@/lib/fileSystem';

const tiptapHarness = vi.hoisted(() => ({
  editor: null as TiptapEditor | null,
  setContentCalls: [] as unknown[][],
  setTextSelectionCalls: [] as unknown[][],
  blurCallCount: 0,
  afterSetContent: null as (() => void) | null,
}));

const safeInvoke = vi.hoisted(() => vi.fn());
const convertFileSrc = vi.hoisted(() => vi.fn((path: string) => `asset://${path}`));
const shellOpen = vi.hoisted(() => vi.fn());
const platform = vi.hoisted(() => ({ mobile: false }));

vi.mock('@/lib/platform', () => ({ isMobilePlatform: () => platform.mobile }));

vi.mock('@tiptap/react', async () => {
  const actual = await vi.importActual<typeof import('@tiptap/react')>('@tiptap/react');

  return {
    ...actual,
    useEditor: (options: Parameters<typeof actual.useEditor>[0], deps?: DependencyList) => {
      const editor = actual.useEditor(options, deps);
      if (editor && editor !== tiptapHarness.editor) {
        const commandManager = editor as unknown as {
          commandManager: {
            rawCommands: Record<string, (...args: unknown[]) => (props: unknown) => boolean>;
          };
        };
        const rawCommands = commandManager.commandManager.rawCommands;
        const originalSetContent = rawCommands.setContent;
        const originalSetTextSelection = rawCommands.setTextSelection;
        const originalBlur = rawCommands.blur;

        rawCommands.setContent = (...args: unknown[]) => {
          tiptapHarness.setContentCalls.push(args);
          const command = originalSetContent(...args);
          return (props: unknown) => {
            const result = command(props);
            tiptapHarness.afterSetContent?.();
            return result;
          };
        };
        rawCommands.setTextSelection = (...args: unknown[]) => {
          tiptapHarness.setTextSelectionCalls.push(args);
          return originalSetTextSelection(...args);
        };
        rawCommands.blur = (...args: unknown[]) => {
          tiptapHarness.blurCallCount += 1;
          return originalBlur(...args);
        };
      }
      tiptapHarness.editor = editor;
      return editor;
    },
  };
});

vi.mock('@/lib/ipc', () => ({
  safeInvoke: (...args: unknown[]) => safeInvoke(...args),
}));

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn().mockResolvedValue(undefined),
  convertFileSrc: (path: string) => convertFileSrc(path),
}));

vi.mock('@tauri-apps/plugin-shell', () => ({
  open: (...args: unknown[]) => shellOpen(...args),
}));

// Stable across renders so a test can assert what the shortcut handlers do,
// not merely that they exist.
const shortcutSpies = vi.hoisted(() => ({
  createNote: vi.fn(),
  options: { current: null as null | Record<string, unknown> },
}));

// Stable across renders so a test can control/assert `useNotes()` and
// `useTrash()` calls.
const notesSpies = vi.hoisted(() => ({
  trashNote: vi.fn(),
  loadDailyNote: vi.fn(),
  loadNote: vi.fn(),
  renameNote: vi.fn(),
  refresh: vi.fn(),
}));

// Stable across renders so a test can assert the delete-failure toast.
const toastSpies = vi.hoisted(() => ({
  success: vi.fn(),
  error: vi.fn(),
}));
const getTemplateContent = vi.hoisted(() => vi.fn());
const processAndSaveImage = vi.hoisted(() => vi.fn());
vi.mock('@/lib', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib')>()),
  processAndSaveImage,
}));

vi.mock('@/hooks', () => ({
  useAutoSave: vi.fn(),
  useKeyboardShortcuts: (options: Record<string, unknown>) => {
    shortcutSpies.options.current = options;
    return {
      showTemplatePicker: false,
      handleTemplateSelect: vi.fn(),
      handleTemplatePickerClose: vi.fn(),
      openTemplatePicker: vi.fn(),
    };
  },
  useNotes: () => ({
    loadDailyNote: notesSpies.loadDailyNote,
    createNote: shortcutSpies.createNote,
    loadNote: notesSpies.loadNote,
    renameNote: notesSpies.renameNote,
    refresh: notesSpies.refresh,
  }),
  useTemplates: () => ({ getTemplateContent }),
  useTrash: () => ({ trashNote: notesSpies.trashNote }),
}));

vi.mock('@/hooks/useToast', () => ({
  useToast: () => toastSpies,
}));

// The stub exposes a delete trigger wired to the real `onDelete` prop so
// tests can reach Editor's own `handleDeleteConfirm` without rendering the
// full (unrelated) footer.
vi.mock('./EditorFooter', () => ({
  EditorFooter: (props: { onDelete: () => void; readOnly?: boolean }) => (
    <footer data-testid="editor-footer" data-read-only={String(!!props.readOnly)}>
      <button onClick={props.onDelete}>Delete note</button>
    </footer>
  ),
}));
vi.mock('./TabBar', () => ({ TabBar: () => <div data-testid="tab-bar" /> }));
vi.mock('./NoteHeader', () => ({
  NoteHeader: (props: { onRename?: unknown }) => (
    <header data-testid="note-header" data-renamable={String(!!props.onRename)} />
  ),
}));
vi.mock('./SelectionToolbar', () => ({ SelectionToolbar: () => null }));
vi.mock('./WritingToolbar', () => ({
  WritingToolbar: () => <div data-testid="writing-toolbar" />,
}));
vi.mock('./ImageToolbar', () => ({ ImageToolbar: () => <div data-testid="image-toolbar" /> }));
const linkModal = vi.hoisted(() => ({
  props: null as null | {
    isOpen: boolean;
    onInsert: (url: string, text?: string) => void;
    initialUrl?: string;
    initialText?: string;
  },
}));
vi.mock('./LinkModal', () => ({
  LinkModal: (props: NonNullable<typeof linkModal.props>) => {
    linkModal.props = props;
    return null;
  },
}));
vi.mock('./ImageModal', () => ({ ImageModal: () => null }));
// ExternalChangeBanner is deliberately NOT mocked: it renders null unless the
// note is in `externallyChanged`, so it is already inert for every test that
// does not seed one — and the write-consent tests below assert its real output.
vi.mock('@/components/backlinks', () => ({
  BacklinksPanel: () => <aside data-testid="backlinks-panel" />,
}));
vi.mock('@/components/templates/EmptyNoteTemplatePicker', () => ({
  EmptyNoteTemplatePicker: (props: { onSelectTemplate: (id: string) => void }) => (
    <div data-testid="empty-note-prompt">
      <button onClick={() => props.onSelectTemplate('example')}>Apply template</button>
    </div>
  ),
}));
vi.mock('@/components/templates/TemplatePickerModal', () => ({
  TemplatePickerModal: () => null,
}));

import { Editor } from './Editor';
import {
  useNoteColorsStore,
  useNoteStore,
  useOverlayStore,
  useQuickSwitcherStore,
  useSettingsStore,
  useTagStore,
  useThemeStore,
  useToastStore,
} from '@/stores';
import { usePluginCommandStore } from '@/stores/pluginCommandStore';
import { useSaveFailureStore } from '@/stores/saveFailureStore';
import { registerAutosaveFlush } from '@/lib/autosaveFlush';
import { insertNoteTable } from './extensions/NoteTables';
import { refreshForgeRoot } from '@/lib/forgeImages';
import {
  htmlToMarkdown,
  markdownToHtml,
  notifyConflictCopy,
  readNoteWithMeta,
  writeNote,
} from '@/lib';

const rangeGetClientRects = Object.getOwnPropertyDescriptor(
  window.Range.prototype,
  'getClientRects'
);
const rangeGetBoundingClientRect = Object.getOwnPropertyDescriptor(
  window.Range.prototype,
  'getBoundingClientRect'
);

beforeAll(() => {
  Object.defineProperties(window.Range.prototype, {
    getClientRects: {
      configurable: true,
      value: () => [],
    },
    getBoundingClientRect: {
      configurable: true,
      value: () => new DOMRect(),
    },
  });
});

afterAll(() => {
  if (rangeGetClientRects) {
    Object.defineProperty(window.Range.prototype, 'getClientRects', rangeGetClientRects);
  } else {
    Reflect.deleteProperty(window.Range.prototype, 'getClientRects');
  }
  if (rangeGetBoundingClientRect) {
    Object.defineProperty(
      window.Range.prototype,
      'getBoundingClientRect',
      rangeGetBoundingClientRect
    );
  } else {
    Reflect.deleteProperty(window.Range.prototype, 'getBoundingClientRect');
  }
});

function note(id: string, content: string, externalRev?: number): Note {
  return {
    id,
    title: id.replace('.md', ''),
    content,
    createdAt: new Date('2026-08-14T09:00:00Z'),
    updatedAt: new Date('2026-08-14T09:00:00Z'),
    isDaily: false,
    isWeekly: false,
    externalRev,
  };
}

function setOpenNotes(currentNote: Note, otherNotes: Note[] = []) {
  useNoteStore.setState({
    openTabs: [currentNote, ...otherNotes],
    activeTabId: currentNote.id,
    currentNote,
  });
}

async function renderEditor(currentNote: Note, otherNotes: Note[] = []) {
  setOpenNotes(currentNote, otherNotes);
  render(<Editor />);

  await waitFor(() => expect(tiptapHarness.editor).not.toBeNull());
  const editor = tiptapHarness.editor as TiptapEditor;
  const editable = document.querySelector('[contenteditable="true"]');
  const scrollContainer = editable?.closest('.editor-paper');
  if (!(scrollContainer instanceof HTMLElement)) {
    throw new Error('Editor scroll container was not rendered');
  }

  return { editor, scrollContainer };
}

async function clickEditorElement(element: HTMLElement) {
  const original = Object.getOwnPropertyDescriptor(document, 'elementFromPoint');
  Object.defineProperty(document, 'elementFromPoint', {
    configurable: true,
    value: () => element,
  });
  try {
    await userEvent.setup().click(element);
  } finally {
    if (original) Object.defineProperty(document, 'elementFromPoint', original);
    else Reflect.deleteProperty(document, 'elementFromPoint');
  }
}

beforeEach(() => {
  platform.mobile = false;
  tiptapHarness.editor = null;
  tiptapHarness.setContentCalls = [];
  tiptapHarness.setTextSelectionCalls = [];
  tiptapHarness.blurCallCount = 0;
  tiptapHarness.afterSetContent = null;
  safeInvoke.mockReset();
  convertFileSrc.mockClear();
  shellOpen.mockReset().mockResolvedValue(undefined);
  notesSpies.trashNote.mockReset().mockResolvedValue(undefined);
  notesSpies.loadDailyNote.mockReset();
  notesSpies.loadNote.mockReset();
  notesSpies.renameNote.mockReset();
  notesSpies.refresh.mockReset().mockResolvedValue(undefined);
  toastSpies.success.mockReset();
  toastSpies.error.mockReset();
  getTemplateContent.mockReset().mockResolvedValue('# Template content');
  processAndSaveImage.mockReset();
  useNoteStore.setState({
    notes: [],
    openTabs: [],
    activeTabId: null,
    currentNote: null,
    isLoading: false,
    isSaving: false,
    unlockedNotes: new Set(),
    externallyChanged: new Map(),
  });
  useSettingsStore.getState().resetToDefaults();
  useQuickSwitcherStore.setState({ pinnedNoteIds: [] });
  useThemeStore.setState({ theme: 'light', baseMode: 'light' });
  useNoteColorsStore.setState({ colors: {}, isLoading: false });
  useTagStore.setState({ allTags: new Map(), selectedTags: [], selectedTag: null });
  usePluginCommandStore.getState().clear();
  useToastStore.setState({ toasts: [] });
});

describe('Editor layout settings', () => {
  it('removes each optional editor chrome surface when disabled', async () => {
    const currentNote = note('notes/first.md', '<p>First note body</p>');
    const secondNote = note('notes/second.md', '<p>Second note body</p>');
    await renderEditor(currentNote, [secondNote]);

    expect(screen.getByTestId('tab-bar')).toBeInTheDocument();
    expect(screen.getByTestId('note-header')).toBeInTheDocument();
    expect(screen.getByTestId('backlinks-panel')).toBeInTheDocument();
    expect(screen.getByTestId('editor-footer')).toBeInTheDocument();

    act(() => {
      useSettingsStore.setState({
        showTabBar: false,
        showNoteHeader: false,
        showBacklinksPanel: false,
        showEditorFooter: false,
      });
    });

    expect(screen.queryByTestId('tab-bar')).not.toBeInTheDocument();
    expect(screen.queryByTestId('note-header')).not.toBeInTheDocument();
    expect(screen.queryByTestId('backlinks-panel')).not.toBeInTheDocument();
    expect(screen.queryByTestId('editor-footer')).not.toBeInTheDocument();
  });

  // ⌘N was wired to `() => { /* Will be handled by parent */ }`. No parent ever
  // did, and the hook calls it as `onNewNote?.()`, so the keypress was consumed
  // and silently discarded — while the welcome screen advertised ⌘N under the
  // wordmark. Asserting the handler exists would have passed against the bug;
  // this asserts it actually creates a note.
  it('colours the page by class and custom properties, with no color-mix inline', async () => {
    useNoteColorsStore.setState({ colors: { 'notes/first.md': 'honey' }, isLoading: false });
    await renderEditor(note('notes/first.md', '<p>First note body</p>'));

    const paper = document.querySelector('.editor-paper') as HTMLElement;
    expect(paper).toHaveClass('note-tinted');
    expect(paper.style.getPropertyValue('--note-tint')).toMatch(/^#[0-9a-f]{6}$/);
    expect(paper.style.getPropertyValue('--note-fallback-dark')).toMatch(/^#[0-9a-f]{6}$/);
    expect(paper.getAttribute('style')).not.toContain('color-mix');
  });

  it('leaves an uncoloured page on the plain paper', async () => {
    await renderEditor(note('notes/first.md', '<p>First note body</p>'));

    const paper = document.querySelector('.editor-paper') as HTMLElement;
    expect(paper).not.toHaveClass('note-tinted');
    expect(paper.style.backgroundColor).toBe('var(--bg-editor)');
  });

  it('wires ⌘N to note creation rather than an empty stub', async () => {
    shortcutSpies.createNote.mockClear();
    await renderEditor(note('notes/first.md', '<p>First note body</p>'));

    const onNewNote = shortcutSpies.options.current?.onNewNote as (() => void) | undefined;
    expect(onNewNote).toBeTypeOf('function');

    onNewNote?.();
    expect(shortcutSpies.createNote).toHaveBeenCalled();
  });

  // The note you open is in the bar, ready to pin, even when it is the only one.
  it('shows the top bar for a single open note', async () => {
    await renderEditor(note('notes/first.md', '<p>First note body</p>'));

    expect(screen.getByTestId('tab-bar')).toBeInTheDocument();
  });

  // Inside the editor column the bar is a row of the column's own flex layout,
  // beside the paper and the footer. As a sibling above an `h-full` editor it
  // once pushed the footer out of view.
  it('keeps the top bar and the footer in the same column', async () => {
    await renderEditor(note('notes/first.md', '<p>First note body</p>'));

    const root = screen.getByTestId('tab-bar').parentElement;
    expect(root).toHaveClass('editor-root');
    expect(screen.getByTestId('editor-footer').parentElement).toBe(root);
  });

  it('with the tab bar off, shows the bar only while something is pinned', async () => {
    useSettingsStore.setState({ showTabBar: false });
    await renderEditor(note('notes/first.md', '<p>First note body</p>'));
    expect(screen.queryByTestId('tab-bar')).not.toBeInTheDocument();

    act(() => useQuickSwitcherStore.getState().togglePinned('notes/first.md'));
    expect(screen.getByTestId('tab-bar')).toBeInTheDocument();
  });

  it('keeps the pins reachable from the welcome screen', () => {
    useQuickSwitcherStore.setState({ pinnedNoteIds: ['notes/roadmap.md'] });
    useSettingsStore.setState({ showTabBar: false });
    render(<Editor />);

    expect(screen.getByTestId('tab-bar').parentElement).toHaveClass('editor-welcome');
  });

  it('pins and unpins the open note from its corner', async () => {
    await renderEditor(note('notes/first.md', '<p>First note body</p>'));

    fireEvent.click(screen.getByRole('button', { name: 'Pin notes/first to the top bar' }));
    expect(useQuickSwitcherStore.getState().pinnedNoteIds).toEqual(['notes/first.md']);
    fireEvent.click(screen.getByRole('button', { name: 'Unpin notes/first from the top bar' }));
    expect(useQuickSwitcherStore.getState().pinnedNoteIds).toEqual([]);
  });
});

describe('Editor writing toolbar', () => {
  it('is on by default on the desktop and follows its setting', async () => {
    await renderEditor(note('notes/first.md', '<p>First note body</p>'));
    expect(screen.getByTestId('writing-toolbar')).toBeInTheDocument();

    act(() => useSettingsStore.setState({ showWritingToolbar: false }));
    expect(screen.queryByTestId('writing-toolbar')).not.toBeInTheDocument();
  });

  // A phone has the formatting row above the keyboard instead.
  it('is never on a phone', async () => {
    platform.mobile = true;
    await renderEditor(note('notes/first.md', '<p>First note body</p>'));
    expect(screen.queryByTestId('writing-toolbar')).not.toBeInTheDocument();
  });

  it('is not offered on a note that is only open for viewing', async () => {
    const locked = note('notes/locked.md', '<p>Secret</p>');
    setOpenNotes(locked);
    useNoteStore.setState({ unlockedNotes: new Set([locked.id]) });
    render(<Editor />);

    await waitFor(() => expect(tiptapHarness.editor?.isEditable).toBe(false));
    expect(screen.queryByTestId('writing-toolbar')).not.toBeInTheDocument();
  });
});

describe('Editor save warning', () => {
  const WARNING = /Couldn't save this note: disk full\. Your changes are kept here/;

  it('warns on the note only while its save fails, and never shows a saving indicator', async () => {
    const other = note('notes/other.md', '<p>Other</p>');
    await renderEditor(note('notes/save.md', '<p>Content</p>'), [other]);
    act(() => useNoteStore.setState({ isSaving: true }));
    expect(screen.queryByText(/Saving|Saved/)).not.toBeInTheDocument();
    act(() => useNoteStore.setState({ isSaving: false }));
    expect(screen.queryByText(WARNING)).not.toBeInTheDocument();

    act(() => useSaveFailureStore.getState().markSaveFailed('notes/save.md', 'disk full'));
    expect(screen.getByText(WARNING)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Try again' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Save as a copy' })).toBeInTheDocument();

    act(() => useNoteStore.getState().switchTab(other.id));
    expect(screen.queryByText(WARNING)).not.toBeInTheDocument();
    act(() => useNoteStore.getState().switchTab('notes/save.md'));
    expect(screen.getByText(WARNING)).toBeInTheDocument();

    act(() => useNoteStore.getState().markNoteSaved('notes/save.md', '<p>Content</p>'));
    expect(screen.queryByText(WARNING)).not.toBeInTheDocument();
  });
});

describe('Editor empty-note template prompt', () => {
  it('hides when typing content and reappears when it is cleared', async () => {
    const { editor } = await renderEditor(note('notes/empty.md', '<p></p>'));
    expect(screen.getByTestId('empty-note-prompt')).toBeInTheDocument();
    act(() => editor.commands.insertContent('Typed'));
    expect(screen.queryByTestId('empty-note-prompt')).not.toBeInTheDocument();
    act(() => editor.commands.clearContent());
    expect(screen.getByTestId('empty-note-prompt')).toBeInTheDocument();
  });

  it('keeps dismissal during unrelated renders and resets it after a note switch', async () => {
    const empty = note('notes/empty.md', '<p></p>');
    const other = note('notes/other.md', '<p>Other</p>');
    await renderEditor(empty, [other]);
    const dismiss = screen.getByTestId('empty-note-prompt').parentElement?.previousElementSibling;
    if (!(dismiss instanceof HTMLElement)) throw new Error('Template dismiss overlay is missing');
    fireEvent.click(dismiss);
    expect(screen.queryByTestId('empty-note-prompt')).not.toBeInTheDocument();
    act(() => useSettingsStore.setState({ showNoteHeader: false }));
    expect(screen.queryByTestId('empty-note-prompt')).not.toBeInTheDocument();
    act(() => useNoteStore.getState().switchTab(other.id));
    expect(screen.queryByTestId('empty-note-prompt')).not.toBeInTheDocument();
    act(() => useNoteStore.getState().switchTab(empty.id));
    expect(screen.getByTestId('empty-note-prompt')).toBeInTheDocument();
  });

  it('applies a template and dismisses the prompt', async () => {
    const { editor } = await renderEditor(note('notes/empty.md', '<p></p>'));
    fireEvent.click(screen.getByRole('button', { name: 'Apply template' }));
    await waitFor(() => expect(editor.getHTML()).toMatch(/<h1[^>]*>Template content<\/h1>/));
    expect(getTemplateContent).toHaveBeenCalledWith('example');
    expect(screen.queryByTestId('empty-note-prompt')).not.toBeInTheDocument();
  });

  it('resets dismissal when empty paragraph content changes', async () => {
    const { editor } = await renderEditor(note('notes/empty.md', '<p></p>'));
    const dismiss = screen.getByTestId('empty-note-prompt').parentElement?.previousElementSibling;
    if (!(dismiss instanceof HTMLElement)) throw new Error('Template dismiss overlay is missing');
    fireEvent.click(dismiss);
    expect(screen.queryByTestId('empty-note-prompt')).not.toBeInTheDocument();
    act(() => editor.commands.setContent('<p></p><p></p>'));
    expect(screen.getByTestId('empty-note-prompt')).toBeInTheDocument();
  });

  it('dismisses after applying a template whose empty content is unchanged', async () => {
    getTemplateContent.mockResolvedValueOnce('');
    const { editor } = await renderEditor(note('notes/empty.md', '<p></p>'));
    fireEvent.click(screen.getByRole('button', { name: 'Apply template' }));
    await waitFor(() => expect(screen.queryByTestId('empty-note-prompt')).not.toBeInTheDocument());
    expect(editor.getHTML()).toBe('<p></p>');
  });
});

describe('Editor links', () => {
  it('opens a tapped mobile link through the native command', async () => {
    platform.mobile = true;
    safeInvoke.mockResolvedValue(undefined);
    const href = 'https://example.com/mobile';
    await renderEditor(note('notes/links.md', `<p><a href="${href}">Open link</a></p>`));

    await clickEditorElement(screen.getByRole('link', { name: 'Open link' }));

    expect(safeInvoke).toHaveBeenCalledWith('open_external_link', { url: href });
    expect(shellOpen).not.toHaveBeenCalled();
  });

  it.each([
    ['web URL', 'https://example.com/docs?from=moldavite'],
    ['email address', 'mailto:hello@example.com'],
  ])('opens an embedded %s with the system handler', async (_label, href) => {
    await renderEditor(note('notes/links.md', `<p><a href="${href}">Open link</a></p>`));

    await clickEditorElement(screen.getByRole('link', { name: 'Open link' }));

    expect(shellOpen).toHaveBeenCalledOnce();
    expect(shellOpen).toHaveBeenCalledWith(href);
  });

  it('does not open unsupported link schemes', async () => {
    await renderEditor(note('notes/links.md', '<p><a href="tel:+15551234567">Call</a></p>'));

    await clickEditorElement(screen.getByRole('link', { name: 'Call' }));

    expect(shellOpen).not.toHaveBeenCalled();
  });

  it('opens a middle-clicked web link with the system handler', async () => {
    const href = 'https://example.com/middle-click';
    await renderEditor(note('notes/links.md', `<p><a href="${href}">Open link</a></p>`));

    fireEvent(
      screen.getByRole('link', { name: 'Open link' }),
      new MouseEvent('auxclick', { bubbles: true, button: 1, cancelable: true })
    );

    expect(shellOpen).toHaveBeenCalledWith(href);
  });
});

describe('Editor content synchronization', () => {
  it('loads note content without emitting an editor update', async () => {
    const currentNote = note('notes/first.md', '<p>First note body</p>');
    setOpenNotes(currentNote);

    render(<Editor />);

    await waitFor(() => {
      expect(tiptapHarness.setContentCalls).toContainEqual([
        '<p>First note body</p>',
        { emitUpdate: false },
      ]);
      expect(tiptapHarness.editor?.getHTML()).toBe('<p>First note body</p>');
    });
  });

  it('keeps your place when the editor is rebuilt under the same note', async () => {
    const currentNote = note('notes/first.md', '<p>abcdefghi</p>');
    const { editor, scrollContainer } = await renderEditor(currentNote);

    await waitFor(() => expect(editor.getHTML()).toBe('<p>abcdefghi</p>'));
    editor.commands.setTextSelection({ from: 3, to: 7 });
    scrollContainer.scrollTop = 140;

    // Toggling a setting in the useEditor dep list swaps the editor instance.
    // The note and its external revision are unchanged, so this is not a note
    // switch and must not throw the reader back to the top.
    act(() => {
      useSettingsStore.setState({ tagsEnabled: false });
    });

    await waitFor(() => expect(tiptapHarness.editor).not.toBe(editor));
    const rebuilt = tiptapHarness.editor as TiptapEditor;
    await waitFor(() => expect(rebuilt.getHTML()).toBe('<p>abcdefghi</p>'));

    // Scroll lives on a container outside the editor, so it survives the swap.
    // The cursor does not: the effect reads selection from the new instance,
    // and the old one is already gone by then. Scroll is the reported symptom.
    const container = document.querySelector('.editor-paper');
    if (!(container instanceof HTMLElement)) throw new Error('no scroll container');
    expect(container.scrollTop).toBe(140);
  });

  it('preserves scroll position and selection during an external reload', async () => {
    const currentNote = note('notes/first.md', '<p>abcdefghi</p>');
    const { editor, scrollContainer } = await renderEditor(currentNote);

    await waitFor(() => expect(editor.getHTML()).toBe('<p>abcdefghi</p>'));
    editor.commands.setTextSelection({ from: 3, to: 7 });
    scrollContainer.scrollTop = 180;
    tiptapHarness.setTextSelectionCalls = [];
    tiptapHarness.afterSetContent = () => {
      scrollContainer.scrollTop = 0;
    };

    act(() => {
      useNoteStore.getState().applyExternalContent(currentNote.id, '<p>externally changed</p>');
    });

    await waitFor(() => {
      expect(editor.getHTML()).toBe('<p>externally changed</p>');
      expect(scrollContainer.scrollTop).toBe(180);
      expect(editor.state.selection.from).toBe(3);
      expect(editor.state.selection.to).toBe(7);
    });
    expect(tiptapHarness.setTextSelectionCalls).toContainEqual([{ from: 3, to: 7 }]);
  });

  it('preserves focus, selection, and scroll when the open note moves folders', async () => {
    const currentNote = note('notes/first.md', '<p>abcdefghi</p>');
    const { editor, scrollContainer } = await renderEditor(currentNote);

    await waitFor(() => expect(editor.getHTML()).toBe('<p>abcdefghi</p>'));
    editor.commands.focus();
    editor.commands.setTextSelection({ from: 3, to: 7 });
    scrollContainer.scrollTop = 190;
    tiptapHarness.setTextSelectionCalls = [];
    tiptapHarness.blurCallCount = 0;
    tiptapHarness.afterSetContent = () => {
      scrollContainer.scrollTop = 0;
    };

    act(() => {
      useNoteStore
        .getState()
        .renameNoteReferences(currentNote.id, 'notes/Projects/first.md', 'first');
    });

    await waitFor(() => {
      expect(scrollContainer.scrollTop).toBe(190);
      expect(editor.state.selection).toMatchObject({ from: 3, to: 7 });
      expect(editor.isFocused).toBe(true);
      expect(useNoteStore.getState().currentNote?.readdressedFrom).toBeUndefined();
    });
    expect(tiptapHarness.setTextSelectionCalls).toContainEqual([{ from: 3, to: 7 }]);
  });

  it('keeps the same editor DOM, never blurring, when a note is renamed under the reader', async () => {
    const currentNote = note('notes/first.md', '<p>abcdefghi</p>');
    const { editor } = await renderEditor(currentNote);
    await waitFor(() => expect(editor.getHTML()).toBe('<p>abcdefghi</p>'));
    const editable = document.querySelector('[contenteditable="true"]');
    const wrapper = editable?.closest('.note-switch-enter');
    expect(wrapper).toBeInstanceOf(HTMLElement);
    editor.commands.focus();
    await waitFor(() => expect(editor.isFocused).toBe(true));
    tiptapHarness.blurCallCount = 0;

    act(() => {
      useNoteStore.getState().renameNoteReferences(currentNote.id, 'notes/renamed.md', 'renamed');
    });

    await waitFor(() =>
      expect(useNoteStore.getState().currentNote?.readdressedFrom).toBeUndefined()
    );
    expect(document.querySelector('[contenteditable="true"]')?.closest('.note-switch-enter')).toBe(
      wrapper
    );
    expect(tiptapHarness.blurCallCount).toBe(0);
  });

  it('resets scroll and does not carry selection to a different note', async () => {
    const firstNote = note('notes/first.md', '<p>abcdefghi</p>');
    const secondNote = note('notes/second.md', '<p>second</p>');
    const { editor, scrollContainer } = await renderEditor(firstNote, [secondNote]);

    await waitFor(() => expect(editor.getHTML()).toBe('<p>abcdefghi</p>'));
    editor.commands.focus();
    await waitFor(() => expect(editor.isFocused).toBe(true));
    editor.commands.setTextSelection({ from: 3, to: 7 });
    scrollContainer.scrollTop = 220;
    tiptapHarness.setTextSelectionCalls = [];
    tiptapHarness.blurCallCount = 0;

    act(() => {
      useNoteStore.getState().switchTab(secondNote.id);
    });

    await waitFor(() => {
      expect(editor.getHTML()).toBe('<p>second</p>');
      expect(scrollContainer.scrollTop).toBe(0);
    });
    expect(tiptapHarness.setTextSelectionCalls).toEqual([]);
    await waitFor(() => {
      expect(tiptapHarness.blurCallCount).toBe(1);
      expect(editor.isFocused).toBe(false);
      expect(window.getSelection()?.rangeCount).toBe(0);
    });
  });

  // A new note opens on its title. Clearing the document selection there left
  // the title focused, keyboard up, taking no characters on iOS.
  it('leaves a field outside the note alone when switching notes', async () => {
    const firstNote = note('notes/first.md', '<p>first</p>');
    const secondNote = note('notes/second.md', '');
    const { editor } = await renderEditor(firstNote, [secondNote]);
    await waitFor(() => expect(editor.getHTML()).toBe('<p>first</p>'));
    const title = document.createElement('input');
    document.body.appendChild(title);
    title.focus();
    // Frames still queued by the previous test's note switch run first.
    await act(() => new Promise((resolve) => setTimeout(resolve, 100)));
    const removeAllRanges = vi.spyOn(window.Selection.prototype, 'removeAllRanges');
    tiptapHarness.blurCallCount = 0;

    act(() => {
      useNoteStore.getState().switchTab(secondNote.id);
    });

    await waitFor(() => expect(editor.getHTML()).toBe('<p></p>'));
    await act(() => new Promise((resolve) => setTimeout(resolve, 100)));
    expect(tiptapHarness.blurCallCount).toBe(0);
    expect(removeAllRanges).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(title);
    removeAllRanges.mockRestore();
    title.remove();
  });
});

describe('Editor external change decisions', () => {
  it('names the attributed agent in the dirty-note prompt', () => {
    const currentNote = note('notes/first.md', '<p>My unsaved edit</p>');
    setOpenNotes(currentNote);
    useNoteStore.setState({
      externallyChanged: new Map([[currentNote.id, 'Claude Code']]),
    });

    render(<Editor />);

    expect(screen.getByRole('dialog')).toHaveTextContent('Claude Code wants to change this note.');
    expect(
      screen.getByText("You have unsaved edits. Accepting replaces them with the agent's version.")
    ).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Accept' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Keep mine' })).toBeInTheDocument();
  });

  it('keeps the generic dirty-note wording when no marker matched', () => {
    const currentNote = note('notes/first.md', '<p>My unsaved edit</p>');
    setOpenNotes(currentNote);
    useNoteStore.setState({
      externallyChanged: new Map([[currentNote.id, null]]),
    });

    render(<Editor />);

    expect(screen.getByRole('dialog')).toHaveTextContent('This note changed on disk.');
    expect(screen.getByRole('button', { name: 'Use disk version' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Keep my version' })).toBeInTheDocument();
  });

  it('keeps mine through the existing autosave path and surfaces its conflict copy', async () => {
    const user = userEvent.setup();
    safeInvoke.mockImplementation(async (command: string) => {
      if (command === 'read_note') {
        return { content: 'disk body', color: null, contentHash: 'disk-hash' };
      }
      if (command === 'write_note') {
        return {
          contentHash: 'mine-hash',
          conflictCopy: 'first (conflict 2026-08-14 1200).md',
        };
      }
      if (command === 'list_notes') return [];
      return undefined;
    });
    await readNoteWithMeta('first.md', false, false);
    const currentNote = note('notes/first.md', '<p>My unsaved edit</p>');
    setOpenNotes(currentNote);
    useNoteStore.setState({
      externallyChanged: new Map([[currentNote.id, 'Claude Code']]),
    });
    const unregisterFlush = registerAutosaveFlush(async () => {
      notifyConflictCopy(await writeNote('first.md', 'My unsaved edit', false, false));
    });
    render(<Editor />);

    await user.click(screen.getByRole('button', { name: 'Keep mine' }));

    await waitFor(() => {
      expect(safeInvoke).toHaveBeenCalledWith('write_note', {
        filename: 'first.md',
        content: 'My unsaved edit',
        isDaily: false,
        isWeekly: false,
        color: null,
        baseHash: 'disk-hash',
        existed: true,
        recreate: false,
      });
    });
    expect(useNoteStore.getState().externallyChanged.has(currentNote.id)).toBe(false);
    expect(useToastStore.getState().toasts[0]).toMatchObject({
      type: 'warning',
      message: expect.stringContaining('first (conflict 2026-08-14 1200).md'),
    });
    unregisterFlush();
  });
});

describe('Editor wiki links', () => {
  it('indexes wiki names once and skips existence work for modification-only saves', async () => {
    const slug = vi.spyOn(fileSystem, 'slugifyNoteName');
    const files = Array.from({ length: 30 }, (_, i) => ({
      name: `Target ${i}.md`,
      isLocked: false,
      path: `notes/Target ${i}.md`,
      isDaily: false,
      isWeekly: false,
    }));
    useNoteStore.setState({ notes: files });
    const body = Array.from(
      { length: 20 },
      (_, i) =>
        `<wiki-link data-target="target-${i}.md" data-label="Target ${i}">Target ${i}</wiki-link>`
    ).join('');
    try {
      await renderEditor(note('notes/links.md', `<p>${body}</p>`));
      await waitFor(() =>
        expect(document.querySelectorAll('wiki-link[data-exists="true"]')).toHaveLength(20)
      );
      expect(slug.mock.calls.filter(([name]) => name === 'Target 0.md')).toHaveLength(1);
      const descendants = vi.spyOn((tiptapHarness.editor as TiptapEditor).state.doc, 'descendants');
      slug.mockClear();
      act(() =>
        useNoteStore.setState({ notes: files.map((file) => ({ ...file, modifiedAt: 100 })) })
      );
      await act(() => new Promise((resolve) => setTimeout(resolve, 50)));
      expect(slug).not.toHaveBeenCalled();
      expect(descendants).not.toHaveBeenCalled();
      act(() => useNoteStore.setState({ notes: files.slice(1) }));
      await waitFor(() =>
        expect(document.querySelector('wiki-link[data-target="target-0.md"]')).toHaveAttribute(
          'data-exists',
          'false'
        )
      );
      act(() => useNoteStore.setState({ notes: files }));
      await waitFor(() =>
        expect(document.querySelector('wiki-link[data-target="target-0.md"]')).toHaveAttribute(
          'data-exists',
          'true'
        )
      );
      act(() =>
        useNoteStore.setState({
          notes: files.map((file, index) => (index === 0 ? { ...file, name: 'Renamed.md' } : file)),
        })
      );
      await waitFor(() =>
        expect(document.querySelector('wiki-link[data-target="target-0.md"]')).toHaveAttribute(
          'data-exists',
          'false'
        )
      );
      act(() => useNoteStore.setState({ notes: [] }));
      await waitFor(() =>
        expect(document.querySelectorAll('wiki-link[data-exists="true"]')).toHaveLength(0)
      );
    } finally {
      vi.restoreAllMocks();
    }
  });

  it('opens a missing daily-note link as the daily note, not a standalone one', async () => {
    const user = userEvent.setup();
    await renderEditor(
      note(
        'notes/links.md',
        '<p><wiki-link data-target="2026-09-22.md" data-label="2026-09-22">2026-09-22</wiki-link></p>'
      )
    );

    const link = document.querySelector('wiki-link');
    if (!(link instanceof HTMLElement)) throw new Error('Wiki link was not rendered');
    fireEvent.click(link);
    await user.click(await screen.findByRole('button', { name: 'Create' }));

    await waitFor(() => expect(notesSpies.loadDailyNote).toHaveBeenCalledOnce());
    const [date] = notesSpies.loadDailyNote.mock.calls[0] as [Date];
    expect([date.getFullYear(), date.getMonth(), date.getDate()]).toEqual([2026, 8, 22]);
    expect(safeInvoke).not.toHaveBeenCalledWith('create_note_from_link', expect.anything());
    expect(notesSpies.loadNote).not.toHaveBeenCalled();
  });
});

describe('Editor tags', () => {
  it('opens the Index filtered to a tapped tag', async () => {
    await renderEditor(note('notes/tags.md', '<p>More #project here</p>'));

    const tag = await waitFor(() => {
      const element = document.querySelector('.tag-mark');
      if (!(element instanceof HTMLElement)) throw new Error('Tag was not decorated');
      return element;
    });
    fireEvent.click(tag);

    expect(useTagStore.getState().selectedTag).toBe('project');
    expect(useOverlayStore.getState().activeOverlay).toBe('index');
    act(() => useOverlayStore.setState({ activeOverlay: null }));
  });

  // WebKit on iOS sends no click for a tap on text in a note, only the pointer events.
  it('opens the Index for a finger tap on a tag, which WebKit sends no click for', async () => {
    platform.mobile = true;
    await renderEditor(note('notes/tags.md', '<p>More #project here</p>'));

    const tag = await waitFor(() => {
      const element = document.querySelector('.tag-mark');
      if (!(element instanceof HTMLElement)) throw new Error('Tag was not decorated');
      return element;
    });
    fireEvent.pointerDown(tag, { pointerType: 'touch', clientX: 10, clientY: 10 });
    fireEvent.pointerUp(tag, { pointerType: 'touch', clientX: 12, clientY: 11 });

    expect(useTagStore.getState().selectedTag).toBe('project');
    expect(useOverlayStore.getState().activeOverlay).toBe('index');
    act(() => useOverlayStore.setState({ activeOverlay: null }));
  });
});

describe('Editor wiki link suggestions', () => {
  it('creates the note from the Create row and links to it without leaving the note', async () => {
    safeInvoke.mockImplementation(async (command: string) =>
      command === 'create_note_from_link' ? 'fix-b.md' : undefined
    );
    const { editor } = await renderEditor(note('notes/links.md', '<p>See </p>'));
    act(() => {
      editor.commands.focus('end');
      editor.commands.insertContent('[[Fix b');
    });

    fireEvent.click(await screen.findByRole('button', { name: /Create “Fix b”/ }));

    await waitFor(() =>
      expect(safeInvoke).toHaveBeenCalledWith('create_note_from_link', { noteName: 'Fix b' })
    );
    await waitFor(() => expect(notesSpies.refresh).toHaveBeenCalledOnce());
    expect(toastSpies.success).toHaveBeenCalledWith('Created "Fix b"');
    const link = document.querySelector('wiki-link');
    expect(link?.getAttribute('data-target')).toBe('fix-b.md');
    expect(link?.textContent).toBe('Fix b');
    expect(notesSpies.loadNote).not.toHaveBeenCalled();
    expect(useNoteStore.getState().currentNote?.id).toBe('notes/links.md');
  });
});

describe('Editor image actions', () => {
  it.each([
    [false, true],
    [true, false],
  ])('with mobile=%s the floating image toolbar is shown: %s', async (mobile, shown) => {
    platform.mobile = mobile;
    await renderEditor(note('notes/image.md', '<p>Body</p>'));
    expect(screen.queryByTestId('image-toolbar') !== null).toBe(shown);
  });

  it.each([
    [true, 'none'],
    [false, null],
  ])('with mobile=%s a tapped image sets inputmode %s', async (mobile, inputMode) => {
    platform.mobile = mobile;
    const { editor } = await renderEditor(
      note('notes/image.md', '<p>Body</p><img src="images/a.png"><p>After</p>')
    );
    const image = await waitFor(() => {
      const element = document.querySelector('img.resizable-image');
      if (!(element instanceof HTMLElement)) throw new Error('Image was not rendered');
      return element;
    });
    let imagePos = -1;
    editor.state.doc.descendants((node, pos) => {
      if (node.type.name === 'image') imagePos = pos;
    });

    fireEvent.pointerDown(image, { pointerType: 'touch' });
    expect(editor.view.dom.getAttribute('inputmode')).toBe(inputMode);
    act(() => {
      editor.commands.setNodeSelection(imagePos);
    });
    expect(editor.view.dom.getAttribute('inputmode')).toBe(inputMode);

    act(() => {
      editor.commands.setTextSelection(2);
    });
    expect(editor.view.dom.getAttribute('inputmode')).toBeNull();
  });
});

describe('Editor wiki links to impossible dates', () => {
  it('creates an ordinary note for a date that does not exist', async () => {
    const user = userEvent.setup();
    safeInvoke.mockImplementation(async (command: string) =>
      command === 'create_note_from_link' ? '2026-02-30.md' : undefined
    );
    await renderEditor(
      note(
        'notes/links.md',
        '<p><wiki-link data-target="2026-02-30.md" data-label="2026-02-30">2026-02-30</wiki-link></p>'
      )
    );

    const link = document.querySelector('wiki-link');
    if (!(link instanceof HTMLElement)) throw new Error('Wiki link was not rendered');
    fireEvent.click(link);
    await user.click(await screen.findByRole('button', { name: 'Create' }));

    await waitFor(() =>
      expect(notesSpies.loadNote).toHaveBeenCalledWith(
        expect.objectContaining({ path: 'notes/2026-02-30.md', isDaily: false })
      )
    );
    expect(notesSpies.loadDailyNote).not.toHaveBeenCalled();
  });
});

describe('Editor missing wiki links', () => {
  it('refreshes the note list after creating the note a link points at', async () => {
    const user = userEvent.setup();
    safeInvoke.mockImplementation(async (command: string) =>
      command === 'create_note_from_link' ? 'delta-missing.md' : undefined
    );
    await renderEditor(
      note(
        'notes/links.md',
        '<p><wiki-link data-target="delta-missing.md" data-label="Delta Missing">Delta Missing</wiki-link></p>'
      )
    );

    const link = document.querySelector('wiki-link');
    if (!(link instanceof HTMLElement)) throw new Error('Wiki link was not rendered');
    fireEvent.click(link);
    await user.click(await screen.findByRole('button', { name: 'Create' }));

    await waitFor(() =>
      expect(notesSpies.loadNote).toHaveBeenCalledWith(
        expect.objectContaining({ path: 'notes/delta-missing.md' })
      )
    );
    expect(notesSpies.refresh).toHaveBeenCalledOnce();
  });

  it.each([
    [
      '<wiki-link data-target="delta-missing.md" data-label="Delta Missing">Delta Missing</wiki-link>',
      'Delta Missing',
    ],
    [
      '<wiki-link data-target="delta-missing.md" data-label="shown" data-raw-target="Delta Missing">shown</wiki-link>',
      'Delta Missing',
    ],
  ])('names the note after the link, not its slug: %s', async (html, name) => {
    const user = userEvent.setup();
    safeInvoke.mockImplementation(async (command: string) =>
      command === 'create_note_from_link' ? 'delta-missing.md' : undefined
    );
    await renderEditor(note('notes/links.md', `<p>${html}</p>`));

    const link = document.querySelector('wiki-link');
    if (!(link instanceof HTMLElement)) throw new Error('Wiki link was not rendered');
    fireEvent.click(link);
    expect(await screen.findByText(`Note "${name}" doesn't exist. Create it?`)).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Create' }));

    await waitFor(() =>
      expect(safeInvoke).toHaveBeenCalledWith('create_note_from_link', { noteName: name })
    );
    await waitFor(() => expect(toastSpies.success).toHaveBeenCalledWith(`Created "${name}"`));
  });
});

describe('Editor delete', () => {
  // The footer's Delete note used to remove the file outright ("This cannot be
  // undone") while the Index moved the same note to the Trash.
  it('moves the note to the Trash with the same confirmation as the Index', async () => {
    const user = userEvent.setup();
    const currentNote = note('notes/Projects/first.md', '<p>First note body</p>');
    await renderEditor(currentNote);

    await user.click(screen.getByRole('button', { name: 'Delete note' }));
    expect(
      screen.getByText('Delete "first"? It will be moved to trash for 7 days.')
    ).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Delete' }));

    await waitFor(() =>
      expect(notesSpies.trashNote).toHaveBeenCalledWith('Projects/first.md', false, false)
    );
    expect(safeInvoke).not.toHaveBeenCalledWith('delete_note', expect.anything());
  });

  it('addresses a daily note by its date', async () => {
    const user = userEvent.setup();
    await renderEditor({
      ...note('daily/2026-09-23.md', '<p>Today</p>'),
      isDaily: true,
      date: '2026-09-23',
    });

    await user.click(screen.getByRole('button', { name: 'Delete note' }));
    await user.click(screen.getByRole('button', { name: 'Delete' }));

    await waitFor(() =>
      expect(notesSpies.trashNote).toHaveBeenCalledWith('2026-09-23.md', true, false)
    );
  });

  // trashNote reports its own failure and puts the tab back; the note stays.
  it('keeps the note when moving it to the Trash fails', async () => {
    const user = userEvent.setup();
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    const currentNote = note('notes/first.md', '<p>First note body</p>');
    notesSpies.trashNote.mockRejectedValueOnce(new Error('disk is full'));
    await renderEditor(currentNote);

    await user.click(screen.getByRole('button', { name: 'Delete note' }));
    await user.click(screen.getByRole('button', { name: 'Delete' }));

    await waitFor(() => expect(notesSpies.trashNote).toHaveBeenCalled());
    consoleError.mockRestore();
    expect(screen.queryByText(/moved to trash for 7 days/)).not.toBeInTheDocument();
    expect(useNoteStore.getState().currentNote?.id).toBe(currentNote.id);
  });
});

describe('Editor view-only notes', () => {
  // A locked note opened with its password is never saved. It used to offer
  // "Start writing...", raise the keyboard and take typing that was lost.
  it('opens an unlocked locked note read-only, with no writing affordances', async () => {
    platform.mobile = true;
    const locked = note('notes/Untitled.md', '');
    setOpenNotes(locked);
    useNoteStore.setState({ unlockedNotes: new Set([locked.id]) });
    render(<Editor />);

    await waitFor(() => expect(tiptapHarness.editor?.isEditable).toBe(false));
    expect(document.querySelector('.tiptap')?.getAttribute('contenteditable')).toBe('false');
    expect(document.querySelector('.tiptap [data-placeholder]')).toBeNull();
    expect(screen.queryByTestId('empty-note-prompt')).toBeNull();
    expect(screen.getByRole('status')).toHaveTextContent('View only · Remove the lock to edit');
    expect(screen.getByTestId('editor-footer')).toHaveAttribute('data-read-only', 'true');
    expect(screen.getByTestId('note-header')).toHaveAttribute('data-renamable', 'false');
    // The formatting bar is lazy; give its import time to resolve.
    await act(() => import('./MobileFormattingBar'));
    expect(screen.queryByRole('toolbar', { name: 'Note formatting' })).toBeNull();
    useNoteStore.setState({ unlockedNotes: new Set() });
  });

  it('keeps an ordinary note editable', async () => {
    platform.mobile = true;
    await renderEditor(note('notes/plain.md', '<p>Body</p>'));
    expect(tiptapHarness.editor?.isEditable).toBe(true);
    expect(await screen.findByRole('toolbar', { name: 'Note formatting' })).toBeInTheDocument();
    expect(screen.queryByText(/View only/)).toBeNull();
    expect(screen.getByTestId('editor-footer')).toHaveAttribute('data-read-only', 'false');
    expect(screen.getByTestId('note-header')).toHaveAttribute('data-renamable', 'true');
  });
});

describe('Editor note content', () => {
  it('keeps a Markdown table as a table through the editor', async () => {
    const markdown = '| a | b |\n| :--- | ---: |\n| **1** | 2 \\| 3 |';
    const { editor } = await renderEditor(note('notes/table.md', markdownToHtml(markdown)));

    expect(editor.state.doc.firstChild?.type.name).toBe('table');
    expect(document.querySelector('.tiptap table th')).not.toBeNull();
    expect(htmlToMarkdown(editor.getHTML())).toBe(markdown);
  });

  it('puts the empty-note prompt and placeholder away once the note holds a table', async () => {
    const { editor } = await renderEditor(note('notes/Untitled (3).md', ''));
    expect(screen.getByTestId('empty-note-prompt')).toBeInTheDocument();
    expect(document.querySelector('.tiptap p')?.getAttribute('data-placeholder')).toBe(
      'Start writing...'
    );

    act(() => {
      editor.commands.focus('start');
      insertNoteTable(editor);
    });

    await waitFor(() => expect(screen.queryByTestId('empty-note-prompt')).toBeNull());
    expect(useNoteStore.getState().currentNote?.content).toContain('<table');

    act(() => {
      editor.commands.insertContentAt(0, '<p></p>');
      editor.commands.setTextSelection(1);
    });
    expect(editor.state.doc.firstChild?.type.name).toBe('paragraph');
    expect(
      document.querySelector('.tiptap > p.is-editor-empty')?.getAttribute('data-placeholder')
    ).toBe('');
    expect(screen.queryByTestId('empty-note-prompt')).toBeNull();
  });

  // The prompt's layer covers the paper, so a tap on the title of an empty
  // note put the caret in the body instead of renaming it.
  it('marks the paper while the empty-note prompt covers it', async () => {
    const { editor } = await renderEditor(note('notes/Untitled (4).md', ''));
    const paper = document.querySelector('.editor-paper');
    expect(paper).toHaveAttribute('data-template-prompt');

    act(() => {
      editor.commands.insertContent('Words');
    });

    await waitFor(() => expect(paper).not.toHaveAttribute('data-template-prompt'));
  });

  it('does not offer templates on a saved note holding only an empty table', async () => {
    await renderEditor(note('notes/grid.md', markdownToHtml('|  |  |\n| --- | --- |\n|  |  |')));

    expect(document.querySelector('.tiptap table')).not.toBeNull();
    expect(screen.queryByTestId('empty-note-prompt')).toBeNull();
  });

  it('shows a Forge-relative image from this Forge and keeps it relative', async () => {
    safeInvoke.mockImplementation(async (command: string) =>
      command === 'get_notes_directory' ? '/Users/me/Forge' : undefined
    );
    await refreshForgeRoot();
    const { editor } = await renderEditor(
      note('notes/image.md', markdownToHtml('<img src="images/a.png" alt="">'))
    );

    await waitFor(() =>
      expect(document.querySelector('.tiptap img')?.getAttribute('src')).toBe(
        'asset:///Users/me/Forge/images/a.png'
      )
    );
    expect(htmlToMarkdown(editor.getHTML())).toBe('<img src="images/a.png" alt="">');
  });
});

describe('Editor undo history across note loads', () => {
  it('does not undo a note switch into the next note', async () => {
    const firstNote = note('notes/first.md', '<p>first body</p>');
    const secondNote = note('notes/second.md', '<p>second body</p>');
    const { editor } = await renderEditor(firstNote, [secondNote]);
    await waitFor(() => expect(editor.getHTML()).toBe('<p>first body</p>'));

    act(() => {
      useNoteStore.getState().switchTab(secondNote.id);
    });
    await waitFor(() => expect(editor.getHTML()).toBe('<p>second body</p>'));

    act(() => {
      editor.commands.undo();
    });

    expect(editor.getHTML()).toBe('<p>second body</p>');
    expect(useNoteStore.getState().currentNote?.content).toBe('<p>second body</p>');
  });

  it('leaves nothing to undo right after a note opens', async () => {
    const { editor } = await renderEditor(note('notes/daily.md', '<p>body</p>'));
    await waitFor(() => expect(editor.getHTML()).toBe('<p>body</p>'));

    expect(editor.can().undo()).toBe(false);
    act(() => {
      editor.commands.undo();
    });
    expect(editor.getHTML()).toBe('<p>body</p>');
  });

  it('still undoes typing done after the note opened', async () => {
    const { editor } = await renderEditor(note('notes/typed.md', '<p>body</p>'));
    await waitFor(() => expect(editor.getHTML()).toBe('<p>body</p>'));

    act(() => {
      editor.commands.insertContentAt(5, ' more');
    });
    expect(editor.getHTML()).toBe('<p>body more</p>');
    act(() => {
      editor.commands.undo();
    });
    expect(editor.getHTML()).toBe('<p>body</p>');
  });

  it('does not undo an external reload back to the older text', async () => {
    const currentNote = note('notes/first.md', '<p>mine</p>');
    const { editor } = await renderEditor(currentNote);
    await waitFor(() => expect(editor.getHTML()).toBe('<p>mine</p>'));
    act(() => {
      editor.commands.insertContentAt(5, ' edited');
    });

    act(() => {
      useNoteStore.getState().applyExternalContent(currentNote.id, '<p>agent version</p>');
    });
    await waitFor(() => expect(editor.getHTML()).toBe('<p>agent version</p>'));

    act(() => {
      editor.commands.undo();
    });
    expect(editor.getHTML()).toBe('<p>agent version</p>');
  });

  it('keeps the phone Undo button disabled until something is typed', async () => {
    platform.mobile = true;
    const firstNote = note('notes/first.md', '<p>first body</p>');
    const secondNote = note('notes/second.md', '<p>second body</p>');
    const { editor } = await renderEditor(firstNote, [secondNote]);
    await waitFor(() => expect(editor.getHTML()).toBe('<p>first body</p>'));
    const undo = await screen.findByRole('button', { name: 'Undo' });
    await waitFor(() => expect(undo).toBeDisabled());

    act(() => {
      editor.commands.insertContentAt(1, 'x');
    });
    await waitFor(() => expect(screen.getByRole('button', { name: 'Undo' })).toBeEnabled());

    act(() => {
      useNoteStore.getState().switchTab(secondNote.id);
    });
    await waitFor(() => expect(editor.getHTML()).toBe('<p>second body</p>'));
    await waitFor(() => expect(screen.getByRole('button', { name: 'Undo' })).toBeDisabled());
  });
});

describe('Editor link editing', () => {
  it('edits the link under the caret instead of inserting another', async () => {
    const { editor } = await renderEditor(
      note('notes/links.md', '<p>See <a href="https://old.example">the docs</a> now</p>')
    );
    await waitFor(() => expect(editor.getHTML()).toContain('the docs'));
    act(() => {
      editor.commands.setTextSelection(8);
    });

    act(() => {
      (shortcutSpies.options.current?.onInsertLink as () => void)();
    });
    expect(linkModal.props).toMatchObject({
      isOpen: true,
      initialUrl: 'https://old.example',
      initialText: 'the docs',
    });

    act(() => {
      linkModal.props?.onInsert('https://new.example', 'the docs');
    });

    expect(editor.getText()).toBe('See the docs now');
    const links = document.querySelectorAll('.tiptap a');
    expect(links).toHaveLength(1);
    expect(links[0]).toHaveAttribute('href', 'https://new.example');
    expect(links[0]).toHaveTextContent('the docs');
  });

  it('replaces the link text when it was changed in the dialog', async () => {
    const { editor } = await renderEditor(
      note('notes/links.md', '<p>See <a href="https://old.example">the docs</a> now</p>')
    );
    await waitFor(() => expect(editor.getHTML()).toContain('the docs'));
    act(() => {
      editor.commands.setTextSelection(8);
      (shortcutSpies.options.current?.onInsertLink as () => void)();
    });

    act(() => {
      linkModal.props?.onInsert('https://new.example', 'the guide');
    });

    expect(editor.getText()).toBe('See the guide now');
    const links = document.querySelectorAll('.tiptap a');
    expect(links).toHaveLength(1);
    expect(links[0]).toHaveAttribute('href', 'https://new.example');
    expect(links[0]).toHaveTextContent('the guide');
  });
});

describe('Editor typing settings', () => {
  it('applies Spell Check and Auto-capitalize without a restart', async () => {
    const { editor } = await renderEditor(note('notes/plain.md', '<p>Body</p>'));
    const dom = editor.view.dom;
    expect(dom).toHaveAttribute('spellcheck', 'true');
    expect(dom).toHaveAttribute('autocapitalize', 'sentences');

    act(() => {
      useSettingsStore.setState({ spellCheck: false, autoCapitalize: false });
    });

    expect(tiptapHarness.editor).toBe(editor);
    expect(dom).toHaveAttribute('spellcheck', 'false');
    expect(dom).toHaveAttribute('autocapitalize', 'off');
  });
});

describe('Editor pending insertions', () => {
  it('drops a template when the originating note is no longer active', async () => {
    let finish!: (value: string) => void;
    const pending = new Promise<string>((resolve) => {
      finish = resolve;
    });
    getTemplateContent.mockReturnValueOnce(pending);
    const first = note('notes/first.md', '<p></p>');
    const second = note('notes/second.md', '<p>Second</p>');
    const { editor } = await renderEditor(first, [second]);
    fireEvent.click(screen.getByRole('button', { name: 'Apply template' }));
    expect(getTemplateContent).toHaveBeenCalled();
    act(() => useNoteStore.getState().switchTab(second.id));
    await act(async () => {
      finish('# Wrong note');
      await pending;
    });
    expect(editor.getText()).toBe('Second');
    expect(useNoteStore.getState().openTabs.find((tab) => tab.id === first.id)?.content).toBe(
      '<p></p>'
    );
    expect(toastSpies.success).not.toHaveBeenCalledWith('Template applied');
  });

  it.each(['paste', 'drop'] as const)(
    'drops a pending image %s when the originating note is no longer active',
    async (kind) => {
      let finish!: (value: string) => void;
      const pending = new Promise<string>((resolve) => {
        finish = resolve;
      });
      processAndSaveImage.mockReturnValueOnce(pending);
      const first = note('notes/first.md', '<p>First</p>');
      const second = note('notes/second.md', '<p>Second</p>');
      const { editor } = await renderEditor(first, [second]);
      const file = new File(['image'], 'picture.png', { type: 'image/png' });
      act(() => {
        if (kind === 'paste') {
          editor.options.editorProps?.handlePaste?.(
            editor.view,
            {
              clipboardData: { items: [{ type: file.type, getAsFile: () => file }] },
              preventDefault: vi.fn(),
            } as unknown as ClipboardEvent,
            null as never
          );
        } else {
          editor.options.editorProps?.handleDrop?.(
            editor.view,
            {
              dataTransfer: { files: [file] },
              preventDefault: vi.fn(),
            } as unknown as DragEvent,
            null as never,
            false
          );
        }
      });
      expect(processAndSaveImage).toHaveBeenCalledWith(file);
      act(() => useNoteStore.getState().switchTab(second.id));
      await act(async () => {
        finish('images/picture.png');
        await pending;
      });
      expect(editor.getHTML()).not.toContain('<img');
      expect(editor.getText()).toBe('Second');
      expect(useNoteStore.getState().openTabs.find((tab) => tab.id === first.id)?.content).toBe(
        '<p>First</p>'
      );
      expect(toastSpies.success).not.toHaveBeenCalledWith('Image added');
    }
  );
});
