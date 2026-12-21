import React, { Suspense, lazy, useState, useRef, useEffect, useMemo, useCallback } from 'react';
import {
  useNotes,
  useFolders,
  useTrash,
  useSidebarContextMenu,
  useSidebarLock,
  useSidebarTags,
  useSidebarDnd,
} from '@/hooks';
import {
  useNoteStore,
  useSettingsStore,
  useTagStore,
  useSearchStore,
  useSemanticStore,
  useNoteSelectionStore,
  useNoteColorsStore,
  useSidebarOrderStore,
  useFolderStore,
  applyManualOrder,
  compareNoteTitles,
  compareNotesBy,
} from '@/stores';
import type { ContentMatch } from '@/stores';
import type { SemanticHit } from '@/lib/semantic';
import { getFolderNameError, getNoteTitleError, listNotes } from '@/lib';
import { acquireAutosavePathChange } from '@/lib/autosaveFlush';
import { PasswordModal } from '@/components/ui';
import { TemplatePickerModal } from '@/components/templates/TemplatePickerModal';
import { useToast } from '@/hooks/useToast';
import { MoveToFolderModal } from './MoveToFolderModal';
import { NoteContextMenu } from './NoteContextMenu';
import { FolderContextMenu } from './FolderContextMenu';
import { SidebarModals } from './SidebarModals';
import { TrashPopover } from './TrashPopover';
import { useTrashConfirmations } from './useTrashConfirmations';
import { BulkActionBar } from './BulkActionBar';
import { BulkExportModal } from './BulkExportModal';

// Modals that only mount on-demand — code-split to keep them out of the
// main bundle. Tiptap + markdown-it + DOMPurify (~200 KB gz) in
// TrashPreviewModal does not need to ship with the first render.
const TrashPreviewModal = lazy(() =>
  import('./TrashPreviewModal').then((m) => ({ default: m.TrashPreviewModal }))
);
const RenameNoteModal = lazy(() =>
  import('@/components/ui/RenameNoteModal').then((m) => ({ default: m.RenameNoteModal }))
);
import { ForgeSwitcher } from './ForgeSwitcher';
import { ManageForgesModal } from './ManageForgesModal';
import { SidebarTagList } from './SidebarTagList';
import { BacklinksSection } from './BacklinksSection';
import { SidebarSearch } from './SidebarSearch';
import { SidebarSearchResults } from './SidebarSearchResults';
import {
  SearchModeChips,
  SemanticIndexingHint,
  SidebarSemanticResults,
} from './SidebarSemanticSearch';
import { SidebarNotesList, nextSortToggle } from './SidebarNotesList';
import { SidebarFolderTree } from './SidebarFolderTree';
import { SidebarDailyList } from './SidebarDailyList';
import { SidebarFooter } from './SidebarFooter';
import { isMobilePlatform } from '@/lib/platform';
import { holdKeyboard } from '@/lib/noteTitleFocus';
import { indexSearchRequest } from '@/components/ChromeShortcutHost';
import type { NoteFile, FolderInfo, TrashedNote } from '@/types';
import type { DropPlace } from '@/stores/sidebarOrderStore';
import { CloseButton } from '@/components/ui/CloseButton';
import { useElementWidth } from '@/hooks/useElementWidth';
import { INDEX_CARD_MIN_WIDTH, indexColumns, indexRows } from './indexGrid';

interface SidebarProps {
  presentation?: 'panel' | 'index';
  autoFocusSearch?: boolean;
  onNavigate?: () => void;
}

type RowClick = (note: NoteFile, event: React.MouseEvent) => void;

function useRowClick(handler: RowClick): RowClick {
  const latest = useRef(handler);
  React.useLayoutEffect(() => {
    latest.current = handler;
  });
  return useCallback((note, event) => latest.current(note, event), []);
}

export function Sidebar({
  presentation = 'panel',
  autoFocusSearch = false,
  onNavigate,
}: SidebarProps) {
  const isIndex = presentation === 'index';
  const {
    notes,
    loadNote,
    loadDailyNote,
    createNote,
    createFromTemplate,
    duplicateNote,
    renameNote,
    refresh: refreshNotes,
  } = useNotes();
  // Only the active note's id is read here (see isNoteActive below), so a
  // content-only edit in the editor does not re-render the whole sidebar.
  const currentNoteId = useNoteStore((state) => state.currentNote?.id ?? null);
  const [indexGridNode, setIndexGridNode] = useState<HTMLDivElement | null>(null);
  const indexGridWidth = useElementWidth(indexGridNode);
  const setSelectedDate = useNoteStore((state) => state.setSelectedDate);
  const lock = useSidebarLock();
  const {
    setIsSettingsOpen,
    tagsEnabled,
    sortOption,
    setSortOption,
    showFoldersSection,
    showBacklinksSection,
  } = useSettingsStore();
  const searchStore = useSearchStore();
  const searchQuery = searchStore.query;
  const searchResults = searchStore.results;
  const searchLoading = searchStore.loading;
  const searchSelectedIndex = searchStore.selectedIndex;
  const searchMode = searchStore.mode;
  const semanticResults = searchStore.semanticResults;
  const isSearchActive = searchQuery.trim().length > 0;
  const semanticState = useSemanticStore((s) => s.state);
  const semanticEnabled = useSemanticStore((s) => s.enabled);
  const semanticReady = semanticState === 'ready';
  const toast = useToast();
  const {
    folders,
    expandedFolders,
    sectionsCollapsed,
    initialize: initializeFolders,
    createNewFolder,
    renameExistingFolder,
    moveNoteToFolder,
    moveFolderToFolder,
    toggleFolder,
    toggleSection,
  } = useFolders();

  const {
    trashedNotes,
    loadTrash,
    trashNote,
    trashFolder,
    restoreNote,
    permanentlyDelete,
    emptyTrash,
    cleanupOld: cleanupOldTrash,
  } = useTrash();

  const {
    allTags,
    selectedTag,
    selectedTags,
    tagSearchQuery,
    setSelectedTag,
    toggleTag,
    clearFilter: clearTagFilter,
    setTagSearchQuery,
  } = useTagStore();
  const { getNoteTags, filterByTag } = useSidebarTags(notes);

  const searchInputRef = useRef<HTMLInputElement>(null);
  const [isCreating, setIsCreating] = useState(false);
  const [newNoteTitle, setNewNoteTitle] = useState('');
  const [noteToDelete, setNoteToDelete] = useState<NoteFile | null>(null);
  const [showDeleteConfirm, setShowDeleteConfirm] = useState(false);
  const [showTemplatePicker, setShowTemplatePicker] = useState(false);
  const [pendingNoteTitle, setPendingNoteTitle] = useState('');
  const [noteToRename, setNoteToRename] = useState<NoteFile | null>(null);

  const [showMoveToFolder, setShowMoveToFolder] = useState(false);
  const [noteToMove, setNoteToMove] = useState<NoteFile | null>(null);
  const [isCreatingFolder, setIsCreatingFolder] = useState(false);
  const [newFolderName, setNewFolderName] = useState('');
  const [isRenamingFolder, setIsRenamingFolder] = useState(false);
  const [folderToRename, setFolderToRename] = useState<FolderInfo | null>(null);
  const [renameFolderName, setRenameFolderName] = useState('');
  const [showDeleteFolderConfirm, setShowDeleteFolderConfirm] = useState(false);
  const [folderToDelete, setFolderToDelete] = useState<FolderInfo | null>(null);

  const [trashPopoverAnchor, setTrashPopoverAnchor] = useState<HTMLElement | null>(null);
  const trashConfirm = useTrashConfirmations({ trashedNotes, permanentlyDelete, emptyTrash });
  const [trashPreviewNote, setTrashPreviewNote] = useState<TrashedNote | null>(null);

  const [createNoteInFolder, setCreateNoteInFolder] = useState<string | null>(null);

  useEffect(() => {
    initializeFolders();
  }, [initializeFolders]);

  useEffect(() => {
    loadTrash();
    cleanupOldTrash();
  }, [loadTrash, cleanupOldTrash]);

  const { noteMenu, folderMenu } = useSidebarContextMenu();

  // Bulk selection state — the store holds the set of selected ids, this
  // component owns the UI affordances (anchor for shift-range, move/trash
  // modals) that sit on top of it.
  const selectionToggle = useNoteSelectionStore((s) => s.toggle);
  const selectionSelectRange = useNoteSelectionStore((s) => s.selectRange);
  const selectionClear = useNoteSelectionStore((s) => s.clear);
  const selectionAnchorRef = useRef<string | null>(null);
  const [showBulkMoveModal, setShowBulkMoveModal] = useState(false);
  const [showManageForges, setShowManageForges] = useState(false);
  const [showBulkTrashConfirm, setShowBulkTrashConfirm] = useState(false);
  const [showBulkExportModal, setShowBulkExportModal] = useState(false);

  const moveNoteAndTrackAnchor = useCallback(
    async (notePath: string, toFolder?: string, options?: { bulk?: boolean }) => {
      const oldPath = notePath.startsWith('notes/') ? notePath : `notes/${notePath}`;
      const newPath = await moveNoteToFolder(notePath, toFolder, options);
      if (selectionAnchorRef.current === oldPath) selectionAnchorRef.current = newPath;
      return newPath;
    },
    [moveNoteToFolder]
  );

  // Root-level drop zones (notes section accepts notes, folders section
  // accepts folders). Lives in a dedicated hook.
  const dnd = useSidebarDnd({ moveNoteToFolder: moveNoteAndTrackAnchor, moveFolderToFolder });

  // Manual sort: the user drags notes and folders into place and we replay
  // that arrangement. Daily notes are excluded by construction — they never
  // pass through here.
  const isManualSort = sortOption === 'manual';
  const noteOrder = useSidebarOrderStore((s) => s.noteOrder);
  const folderOrder = useSidebarOrderStore((s) => s.folderOrder);

  const allStandaloneNotes = useMemo(() => {
    const standalone = notes.filter((n) => !n.isDaily && !n.isWeekly);
    if (isManualSort) return applyManualOrder(standalone, (n) => n.path, noteOrder);
    return standalone.sort(compareNotesBy(sortOption));
  }, [notes, isManualSort, noteOrder, sortOption]);

  // Both sorts are stable, so filtering the sorted list gives the order sorting
  // the subset would.
  const unfiledNotes = useMemo(
    () => allStandaloneNotes.filter((n) => !n.folderPath),
    [allStandaloneNotes]
  );

  const notesByFolder = useMemo(() => {
    const byFolder = new Map<string, NoteFile[]>();
    for (const note of allStandaloneNotes) {
      if (!note.folderPath) continue;
      const inFolder = byFolder.get(note.folderPath);
      if (inFolder) inFolder.push(note);
      else byFolder.set(note.folderPath, [note]);
    }
    return byFolder;
  }, [allStandaloneNotes]);

  // The tree with every level put in the user's order. Each level is ranked
  // only against its own siblings, so one array covers the whole tree.
  const orderedFolders = useMemo(() => {
    if (!isManualSort) return folders;
    const order = (level: FolderInfo[]): FolderInfo[] =>
      applyManualOrder(level, (f) => f.path, folderOrder).map((f) =>
        f.children.length > 0 ? { ...f, children: order(f.children) } : f
      );
    return order(folders);
  }, [folders, folderOrder, isManualSort]);

  /**
   * Manual mode starts from A–Z. `list_notes` returns notes in whatever order
   * the directory scan produced — folders are sorted by name in the backend,
   * notes are not — so without a starting point, picking Manual would scramble
   * the list before the user had arranged anything. Only ever fills an empty
   * arrangement, so it cannot overwrite one.
   */
  useEffect(() => {
    if (!isManualSort) return;
    useSidebarOrderStore
      .getState()
      .seedNotes(
        [...notes.filter((n) => !n.isDaily && !n.isWeekly)]
          .sort(compareNoteTitles)
          .map((n) => n.path)
      );
  }, [isManualSort, notes]);

  /**
   * Reorder handlers read the stores directly instead of closing over derived
   * state. They are handed to every memoized row, so a stable identity keeps
   * the list from re-rendering wholesale — and reading fresh state is what
   * makes that stability safe.
   */
  const handleNoteReorder = useCallback(
    (draggedPath: string, targetPath: string, place: DropPlace) => {
      const all = useNoteStore.getState().notes;
      const target = all.find((n) => n.path === targetPath);
      if (!target) return;
      const { noteOrder: order, moveNote } = useSidebarOrderStore.getState();
      const siblings = applyManualOrder(
        all.filter((n) => !n.isDaily && !n.isWeekly && n.folderPath === target.folderPath),
        (n) => n.path,
        order
      ).map((n) => n.path);
      moveNote(draggedPath, targetPath, siblings, place);
    },
    []
  );

  const handleFolderReorder = useCallback(
    (draggedPath: string, targetPath: string, place: DropPlace) => {
      const parentOf = (path: string) => path.slice(0, path.lastIndexOf('/') + 1);
      const flatten = (level: FolderInfo[]): FolderInfo[] =>
        level.flatMap((f) => [f, ...flatten(f.children)]);
      const { folderOrder: order, moveFolder } = useSidebarOrderStore.getState();
      const siblings = applyManualOrder(
        flatten(useFolderStore.getState().folders).filter(
          (f) => parentOf(f.path) === parentOf(targetPath)
        ),
        (f) => f.path,
        order
      ).map((f) => f.path);
      moveFolder(draggedPath, targetPath, siblings, place);
    },
    []
  );

  const dailyNotes = useMemo(() => notes.filter((n) => n.isDaily), [notes]);

  // Filter notes based on tag (search is handled separately with
  // full-text results from the backend).
  const displayedNotes = useMemo(() => {
    if (selectedTags.length > 0) {
      return filterByTag(notes);
    }
    return unfiledNotes;
  }, [unfiledNotes, filterByTag, selectedTags.length, notes]);

  useEffect(() => {
    const focusSearch = () => {
      indexSearchRequest.pending = false;
      searchInputRef.current?.focus();
    };
    window.addEventListener('moldavite:focus-index-search', focusSearch);
    return () => window.removeEventListener('moldavite:focus-index-search', focusSearch);
  }, []);

  useEffect(() => {
    if (!autoFocusSearch && !indexSearchRequest.pending) return;
    let focusFrame = 0;
    const trapFrame = window.requestAnimationFrame(() => {
      focusFrame = window.requestAnimationFrame(() => {
        searchInputRef.current?.focus();
        indexSearchRequest.pending = false;
      });
    });
    return () => {
      window.cancelAnimationFrame(trapFrame);
      window.cancelAnimationFrame(focusFrame);
    };
  }, [autoFocusSearch]);

  // If the semantic index becomes unavailable (feature disabled, Forge
  // switch, rebuild) while the user is in semantic mode, fall back to
  // keyword search — the chips disappear along with it.
  useEffect(() => {
    if (searchMode === 'semantic' && !semanticReady) {
      searchStore.setMode('keyword');
    }
  }, [searchMode, semanticReady, searchStore]);

  /** Open a note by its forge-relative path ("notes/foo/bar.md", "daily/…"). */
  const openNoteByPath = (path: string) => {
    // The in-memory note store keeps paths in the same forge-relative form.
    const note = notes.find((n) => n.path === path);
    if (note) {
      if (note.isLocked) {
        handleUnlockNote(note);
      } else {
        loadNote(note);
        onNavigate?.();
      }
    } else {
      console.error('[Sidebar] search match had no matching note in store:', path);
    }
  };

  /** Map a full-text search ContentMatch back to a loadable NoteFile. */
  const openSearchMatch = (match: ContentMatch) => openNoteByPath(match.path);

  /** Open a semantic search hit (same forge-relative path addressing). */
  const openSemanticHit = (hit: SemanticHit) => openNoteByPath(hit.path);

  const activeSearchResultsCount =
    searchMode === 'semantic' ? semanticResults.length : searchResults.length;

  const handleSearchKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === 'Escape') {
      searchStore.clear();
      searchInputRef.current?.blur();
    } else if (e.key === 'Enter' && activeSearchResultsCount > 0) {
      const idx = Math.max(0, Math.min(activeSearchResultsCount - 1, searchSelectedIndex));
      if (searchMode === 'semantic') {
        openSemanticHit(semanticResults[idx]);
      } else {
        openSearchMatch(searchResults[idx]);
      }
      searchInputRef.current?.blur();
    } else if (e.key === 'ArrowDown') {
      e.preventDefault();
      searchStore.moveSelection(1);
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      searchStore.moveSelection(-1);
    }
  };

  // A phone opens a new note straight away, on its title, with the keyboard
  // up; its templates are one tap away in the empty note. The desktop asks
  // for the name and a template first.
  const startNewNote = (folder: string | null = null) => {
    if (isMobilePlatform()) {
      void createNote('Untitled', folder, { discardIfLeftEmpty: true });
      onNavigate?.();
      return;
    }
    setCreateNoteInFolder(folder);
    setIsCreating(true);
  };

  const handleCreateNote = async () => {
    const error = getNoteTitleError(newNoteTitle);
    if (!error) {
      setPendingNoteTitle(newNoteTitle.trim());
      setNewNoteTitle('');
      setIsCreating(false);
      setShowTemplatePicker(true);
    }
  };

  const handleTemplateSelect = async (templateId: string | null) => {
    setShowTemplatePicker(false);
    const targetFolder = createNoteInFolder;
    if (templateId) {
      try {
        await createFromTemplate(pendingNoteTitle, templateId, false, targetFolder);
        toast.success('Note created from template');
      } catch (error) {
        console.error('[Sidebar] Failed to create note from template:', error);
        toast.error('Failed to create note from template');
        await createNote(pendingNoteTitle, targetFolder);
      }
    } else {
      await createNote(pendingNoteTitle, targetFolder);
    }
    setPendingNoteTitle('');
    setCreateNoteInFolder(null);
  };

  const handleTemplatePickerClose = () => {
    setShowTemplatePicker(false);
    setPendingNoteTitle('');
    setCreateNoteInFolder(null);
  };

  const handleCancelCreate = () => {
    setNewNoteTitle('');
    setIsCreating(false);
    setCreateNoteInFolder(null);
  };

  const handleTodayClick = () => {
    const today = new Date();
    setSelectedDate(today);
    loadDailyNote(today);
    onNavigate?.();
  };

  const isNoteActive = (note: NoteFile) => {
    if (!currentNoteId) return false;
    return currentNoteId === note.path;
  };

  const handleDeleteClick = (e: React.MouseEvent, note: NoteFile) => {
    e.stopPropagation();
    setNoteToDelete(note);
    setShowDeleteConfirm(true);
  };

  const handleDeleteConfirm = async () => {
    if (!noteToDelete) return;

    try {
      let relativePath: string;
      if (noteToDelete.isDaily) {
        relativePath = noteToDelete.name;
      } else {
        relativePath = noteToDelete.path.startsWith('notes/')
          ? noteToDelete.path.slice(6)
          : noteToDelete.name;
      }
      await trashNote(relativePath, noteToDelete.isDaily || false, noteToDelete.isWeekly || false);
    } catch (error) {
      console.error('[Sidebar] Trash failed:', error);
    } finally {
      setNoteToDelete(null);
      setShowDeleteConfirm(false);
    }
  };

  const handleDeleteCancel = () => {
    setNoteToDelete(null);
    setShowDeleteConfirm(false);
  };

  const handleContextMenu = noteMenu.open;
  const closeContextMenu = noteMenu.close;

  // Lock/Unlock handlers — thin wrappers that close the context menu too.
  // Each runs in the tap, so on a phone it holds the keyboard up for the
  // password field that mounts after it.
  const handleLockNote = (note: NoteFile) => {
    if (isMobilePlatform()) holdKeyboard();
    lock.openLock(note);
    closeContextMenu();
  };
  const handleUnlockNote = (note: NoteFile) => {
    if (isMobilePlatform()) holdKeyboard();
    lock.openUnlock(note);
    closeContextMenu();
  };
  const pendingUnlock = useNoteStore((state) => state.pendingUnlock);
  const { openUnlock } = lock;
  const [closeIndexOnCancel, setCloseIndexOnCancel] = useState(false);
  useEffect(() => {
    if (!pendingUnlock) return;
    const { pendingUnlockOpenedIndex, clearPendingUnlock } = useNoteStore.getState();
    clearPendingUnlock();
    setCloseIndexOnCancel(pendingUnlockOpenedIndex);
    openUnlock(pendingUnlock);
  }, [pendingUnlock, openUnlock]);
  const handlePermanentUnlock = (note: NoteFile) => {
    if (isMobilePlatform()) holdKeyboard();
    lock.openPermanentUnlock(note);
    closeContextMenu();
  };

  const handleMoveToFolder = (note: NoteFile) => {
    setNoteToMove(note);
    setShowMoveToFolder(true);
    closeContextMenu();
  };

  const handleMoveToFolderSelect = async (folderPath: string | null) => {
    if (!noteToMove) return;

    const relativePath = noteToMove.path.startsWith('notes/')
      ? noteToMove.path.slice(6)
      : noteToMove.path;

    await moveNoteAndTrackAnchor(relativePath, folderPath ?? undefined);
    setNoteToMove(null);
    setShowMoveToFolder(false);
  };

  const handleCreateFolder = async () => {
    const name = newFolderName.trim();
    const error = getFolderNameError(name);
    if (error) {
      toast.error(error);
      return;
    }

    try {
      await createNewFolder(name);
    } catch {
      // useFolders showed the error; the modal stays open to fix the name.
      return;
    }
    setNewFolderName('');
    setIsCreatingFolder(false);
  };

  const handleFolderContextMenu = (e: React.MouseEvent, folder: FolderInfo) =>
    folderMenu.open(folder, e);
  const closeFolderContextMenu = folderMenu.close;

  const handleRenameFolder = (folder: FolderInfo) => {
    setFolderToRename(folder);
    setRenameFolderName(folder.name);
    setIsRenamingFolder(true);
    closeFolderContextMenu();
  };

  const handleRenameFolderSubmit = async () => {
    if (!folderToRename) return;

    const name = renameFolderName.trim();
    const error = getFolderNameError(name);
    if (error) {
      toast.error(error);
      return;
    }

    if (name !== folderToRename.name) {
      try {
        await renameExistingFolder(folderToRename.path, name);
      } catch {
        // useFolders showed the error; the modal stays open to fix the name.
        return;
      }
    }
    setFolderToRename(null);
    setRenameFolderName('');
    setIsRenamingFolder(false);
  };

  const handleDeleteFolder = (folder: FolderInfo) => {
    setFolderToDelete(folder);
    setShowDeleteFolderConfirm(true);
    closeFolderContextMenu();
  };

  const handleDeleteFolderConfirm = async () => {
    try {
      if (folderToDelete) await trashFolder(folderToDelete.path);
    } catch {
      // useTrash showed the error.
    } finally {
      setFolderToDelete(null);
      setShowDeleteFolderConfirm(false);
    }
  };

  const handleNoteDrop = async (notePath: string, toFolder: string) => {
    await moveNoteAndTrackAnchor(notePath, toFolder);
  };

  const handleFolderDrop = async (folderPath: string, toFolder: string) => {
    await moveFolderToFolder(folderPath, toFolder);
  };

  const handleSidebarNoteClick = useRowClick((note, e) => {
    if (note.isLocked) {
      handleUnlockNote(note);
    } else {
      const inNewTab = e.metaKey || e.ctrlKey;
      loadNote(note, inNewTab);
      onNavigate?.();
    }
  });

  /**
   * Flat list of note ids (paths) in display order, used to resolve
   * shift-click ranges. Kept in one place so ordering is consistent whether
   * the user shift-clicks in the unfiled notes, a folder, or a mix of both
   * (folders appear in tree order between their parent and next sibling).
   *
   * Notes inside collapsed folders are excluded — a user who can't see them
   * almost certainly didn't mean to include them in a visual range.
   */
  const getVisibleNoteIds = () => {
    const ids: string[] = [];
    if (!sectionsCollapsed.notes) {
      for (const n of displayedNotes) ids.push(n.path);
    }
    const walk = (fs: FolderInfo[]) => {
      for (const f of fs) {
        if (!expandedFolders.includes(f.path)) continue;
        // Child folders render before child notes (see FolderItem)
        if (f.children.length > 0) walk(f.children);
        for (const n of notesByFolder.get(f.path) ?? []) ids.push(n.path);
      }
    };
    if (showFoldersSection && !sectionsCollapsed.folders) walk(orderedFolders);
    return ids;
  };

  const handleSelectionClick = useRowClick((note, e) => {
    const id = note.path;
    if (e.shiftKey && selectionAnchorRef.current) {
      // Range select between anchor and this row in whatever order they appear
      const visibleNoteIds = getVisibleNoteIds();
      const anchor = selectionAnchorRef.current;
      const a = visibleNoteIds.indexOf(anchor);
      const b = visibleNoteIds.indexOf(id);
      if (a === -1 || b === -1) {
        // Anchor is no longer visible — fall back to toggle behaviour
        selectionToggle(id);
        selectionAnchorRef.current = id;
        return;
      }
      const [lo, hi] = a < b ? [a, b] : [b, a];
      selectionSelectRange(visibleNoteIds.slice(lo, hi + 1));
      return;
    }
    // Cmd/Ctrl click — toggle and update the anchor so a follow-up shift-click
    // ranges from here.
    selectionToggle(id);
    selectionAnchorRef.current = id;
  });

  /** Resolve selected ids back to NoteFile objects (current snapshot). */
  const resolveSelectedNotes = (): NoteFile[] => {
    const ids = useNoteSelectionStore.getState().selectedIds;
    return notes.filter((n) => ids.has(n.path));
  };

  const refreshAfterBulk = async (includeTrash: boolean) => {
    const release = await acquireAutosavePathChange();
    try {
      await Promise.all([
        listNotes()
          .then(useNoteStore.getState().setNotes)
          .catch((error) => {
            console.error('[Sidebar] Failed to refresh notes:', error);
          }),
        includeTrash && loadTrash(),
      ]);
    } finally {
      release();
    }
  };

  const handleBulkMoveSelect = async (folderPath: string | null) => {
    const selected = resolveSelectedNotes();
    setShowBulkMoveModal(false);
    if (selected.length === 0) return;
    selectionClear();
    selectionAnchorRef.current = null;

    const results = await Promise.allSettled(
      selected.map((n) => {
        const relative = n.path.startsWith('notes/') ? n.path.slice(6) : n.path;
        return moveNoteAndTrackAnchor(relative, folderPath ?? undefined, { bulk: true });
      })
    );
    await refreshAfterBulk(false);
    const failed = results.filter((r) => r.status === 'rejected').length;
    if (failed > 0) {
      toast.error(`Failed to move ${failed} note${failed === 1 ? '' : 's'}`);
    } else {
      toast.success(`Moved ${selected.length} note${selected.length === 1 ? '' : 's'}`);
    }
  };

  const handleBulkTrashConfirm = async () => {
    const selected = resolveSelectedNotes();
    setShowBulkTrashConfirm(false);
    if (selected.length === 0) return;

    const results = await Promise.allSettled(
      selected.map((n) => {
        const relative = n.isDaily
          ? n.name
          : n.path.startsWith('notes/')
            ? n.path.slice(6)
            : n.name;
        return trashNote(relative, n.isDaily || false, n.isWeekly || false, { bulk: true });
      })
    );
    await refreshAfterBulk(true);
    const failed = results.filter((r) => r.status === 'rejected').length;

    if (failed > 0) {
      toast.error(`Failed to trash ${failed} note${failed === 1 ? '' : 's'}`);
    } else {
      toast.success(`Moved ${selected.length} note${selected.length === 1 ? '' : 's'} to trash`);
    }
    selectionClear();
  };

  const handleSidebarRootClick = (e: React.MouseEvent) => {
    // Only clear when the user clicks truly-empty sidebar chrome. Note rows,
    // folder rows, buttons etc. call stopPropagation (or are interactive
    // elements handled above this), so clicks on them never bubble here.
    if (e.target === e.currentTarget) {
      if (useNoteSelectionStore.getState().selectedIds.size > 0) {
        selectionClear();
        selectionAnchorRef.current = null;
      }
    }
  };

  // Esc clears the selection — registered centrally in useKeyboardShortcuts.
  // We still reset the local anchor ref alongside it, which is why we keep
  // a lightweight listener here.
  useEffect(() => {
    const handle = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      if (useNoteSelectionStore.getState().selectedIds.size === 0) return;
      selectionAnchorRef.current = null;
    };
    window.addEventListener('keydown', handle);
    return () => window.removeEventListener('keydown', handle);
  }, []);

  // Keep the store pristine across unmounts (e.g. hot reload in dev).
  useEffect(() => {
    return () => {
      selectionClear();
    };
  }, [selectionClear]);

  // The Index's cards in order, each with whether it is folded. Backlinks has
  // a card only while a note is open, as BacklinksSection draws nothing else.
  const indexCards = [
    sectionsCollapsed.notes,
    ...(showFoldersSection ? [sectionsCollapsed.folders] : []),
    sectionsCollapsed.daily,
    ...(tagsEnabled ? [sectionsCollapsed.tags] : []),
    ...(showBacklinksSection && currentNoteId ? [sectionsCollapsed.backlinks] : []),
  ];
  // mobile.css keeps the Index in one column at every width, so the cards
  // are never sized as rows there.
  const indexColumnCount =
    indexGridWidth === null
      ? null
      : isMobilePlatform()
        ? 1
        : indexColumns(indexGridWidth, indexCards.length);
  // One column stacks the cards down the page and sizes them like the pinned
  // column does; side by side, the rows split the window's height.
  const indexGridStyle: React.CSSProperties =
    indexColumnCount === null
      ? {
          display: 'grid',
          gridTemplateColumns: `repeat(auto-fit, minmax(${INDEX_CARD_MIN_WIDTH}px, 1fr))`,
          alignItems: 'start',
        }
      : indexColumnCount === 1
        ? { display: 'flex', flexDirection: 'column' }
        : {
            display: 'grid',
            gridTemplateColumns: `repeat(${indexColumnCount}, minmax(0, 1fr))`,
            gridTemplateRows: indexRows(indexCards, indexColumnCount),
          };

  return (
    <div
      className={`flex flex-col h-full select-none relative${isIndex ? ' index-overlay-content' : ''}`}
      style={{ color: 'var(--text-primary)', padding: isIndex ? '8px 20px 0' : undefined }}
      onClick={handleSidebarRootClick}
    >
      <SidebarModals
        deleteNote={showDeleteConfirm ? noteToDelete : null}
        onDeleteNoteConfirm={handleDeleteConfirm}
        onDeleteNoteCancel={handleDeleteCancel}
        isCreatingNote={isCreating}
        newNoteTitle={newNoteTitle}
        onNewNoteTitleChange={setNewNoteTitle}
        onCreateNote={handleCreateNote}
        onCancelCreateNote={handleCancelCreate}
        isCreatingFolder={isCreatingFolder}
        newFolderName={newFolderName}
        onNewFolderNameChange={setNewFolderName}
        onCreateFolder={handleCreateFolder}
        onCancelCreateFolder={() => setIsCreatingFolder(false)}
        renamingFolder={isRenamingFolder ? folderToRename : null}
        renameFolderName={renameFolderName}
        onRenameFolderNameChange={setRenameFolderName}
        onRenameFolderSubmit={handleRenameFolderSubmit}
        onCancelRenameFolder={() => setIsRenamingFolder(false)}
        deleteFolder={showDeleteFolderConfirm ? folderToDelete : null}
        onDeleteFolderConfirm={handleDeleteFolderConfirm}
        onDeleteFolderCancel={() => {
          setShowDeleteFolderConfirm(false);
          setFolderToDelete(null);
        }}
      />

      {/* Password Modal for Lock/Unlock */}
      {lock.mode && lock.noteToLock && (
        <PasswordModal
          isOpen={true}
          onClose={() => {
            lock.close();
            // Opened from a link, the graph or Search to ask for the password:
            // cancelling goes back to where that was, not to the Index.
            if (closeIndexOnCancel) {
              setCloseIndexOnCancel(false);
              onNavigate?.();
            }
          }}
          onSubmit={async (password) => {
            const opensNote = lock.mode === 'unlock';
            await lock.submit(password, notes);
            if (opensNote) onNavigate?.();
          }}
          mode={lock.mode}
          noteTitle={lock.noteToLock.name.replace(/\.md$/, '')}
        />
      )}

      {/* Context Menu */}
      {noteMenu.target && (
        <NoteContextMenu
          note={noteMenu.target}
          position={noteMenu.position}
          onOpenInNewTab={(note) => loadNote(note, true)}
          onDuplicate={async (note) => {
            await duplicateNote(note);
            await useNoteColorsStore.getState().loadColors();
          }}
          onRename={setNoteToRename}
          onLock={handleLockNote}
          onUnlock={handleUnlockNote}
          onPermanentUnlock={handlePermanentUnlock}
          onMoveToFolder={handleMoveToFolder}
          onDelete={handleDeleteClick}
          onClose={closeContextMenu}
        />
      )}

      {noteToRename && (
        <Suspense fallback={null}>
          <RenameNoteModal
            note={noteToRename}
            onRename={renameNote}
            onClose={() => setNoteToRename(null)}
          />
        </Suspense>
      )}

      {/* Template Picker Modal */}
      <TemplatePickerModal
        isOpen={showTemplatePicker}
        onClose={handleTemplatePickerClose}
        onSelect={handleTemplateSelect}
        title={`Choose a template for "${pendingNoteTitle}"`}
      />

      {/* Move to Folder Modal */}
      {noteToMove && (
        <MoveToFolderModal
          isOpen={showMoveToFolder}
          onClose={() => {
            setShowMoveToFolder(false);
            setNoteToMove(null);
          }}
          onSelect={handleMoveToFolderSelect}
          folders={folders}
          noteFilename={noteToMove.name}
        />
      )}

      {/* Folder Context Menu */}
      {folderMenu.target && (
        <FolderContextMenu
          folder={folderMenu.target}
          position={folderMenu.position}
          onNewNoteInFolder={(folder) => {
            startNewNote(folder.path);
            closeFolderContextMenu();
          }}
          onRename={handleRenameFolder}
          onDelete={handleDeleteFolder}
          onClose={closeFolderContextMenu}
        />
      )}

      {/* Forge switcher (above search) */}
      <ForgeSwitcher onManage={() => setShowManageForges(true)} />

      <ManageForgesModal isOpen={showManageForges} onClose={() => setShowManageForges(false)} />

      {/* Search Bar */}
      <SidebarSearch
        ref={searchInputRef}
        query={searchQuery}
        onChange={searchStore.setQuery}
        onKeyDown={handleSearchKeyDown}
        onClear={searchStore.clear}
        isSearching={searchLoading}
      />

      {/* Search mode chips (only once the semantic index is ready) */}
      {isSearchActive && semanticReady && (
        <SearchModeChips mode={searchMode} onModeChange={searchStore.setMode} />
      )}
      {isSearchActive &&
        semanticEnabled &&
        (semanticState === 'indexing' || semanticState === 'downloading') && (
          <SemanticIndexingHint />
        )}

      <div className="flex-1 overflow-y-auto">
        {isSearchActive ? (
          searchMode === 'semantic' && semanticReady ? (
            <SidebarSemanticResults
              query={searchQuery}
              hits={semanticResults}
              loading={searchLoading}
              selectedIndex={searchSelectedIndex}
              onSelect={searchStore.setSelectedIndex}
              onOpen={openSemanticHit}
              onClear={searchStore.clear}
            />
          ) : (
            <SidebarSearchResults
              query={searchQuery}
              results={searchResults}
              loading={searchLoading}
              selectedIndex={searchSelectedIndex}
              onSelect={searchStore.setSelectedIndex}
              onOpen={openSearchMatch}
              onClear={searchStore.clear}
            />
          )
        ) : (
          <div
            ref={isIndex ? setIndexGridNode : undefined}
            className={isIndex ? 'app-index-grid' : 'sidebar-sections py-2'}
            data-stacked={indexColumnCount === 1 || undefined}
            style={isIndex ? indexGridStyle : undefined}
          >
            <div
              className={isIndex ? 'index-card app-overlay-section' : 'index-card'}
              style={isIndex ? ({ '--index': 0 } as React.CSSProperties) : undefined}
            >
              <SidebarNotesList
                notes={displayedNotes}
                isCollapsed={sectionsCollapsed.notes}
                onToggleSection={() => toggleSection('notes')}
                title={selectedTags.length > 0 ? 'Notes (filtered)' : 'Notes'}
                count={selectedTags.length > 0 ? displayedNotes.length : unfiledNotes.length}
                sortOption={sortOption}
                onSortToggle={() => setSortOption(nextSortToggle(sortOption))}
                onNewNote={() => startNewNote()}
                onNoteClick={handleSidebarNoteClick}
                onNoteSelectionClick={handleSelectionClick}
                onNoteContextMenu={handleContextMenu}
                isNoteActive={isNoteActive}
                getNoteTags={tagsEnabled ? getNoteTags : undefined}
                onNoteReorder={isManualSort ? handleNoteReorder : undefined}
                isDragOverRoot={dnd.isDragOverRoot}
                onRootDragEnter={dnd.onRootDragEnter}
                onRootDragOver={dnd.onRootDragOver}
                onRootDragLeave={dnd.onRootDragLeave}
                onRootDrop={dnd.onRootDrop}
                showEmptyState={displayedNotes.length === 0 && selectedTags.length === 0}
                showFilteredEmptyState={displayedNotes.length === 0 && selectedTags.length > 0}
                filteredEmptyTagCount={selectedTags.length}
              />
            </div>

            {showFoldersSection && (
              <div
                className={isIndex ? 'index-card app-overlay-section' : 'index-card'}
                style={isIndex ? ({ '--index': 1 } as React.CSSProperties) : undefined}
              >
                <SidebarFolderTree
                  folders={orderedFolders}
                  notesByFolder={notesByFolder}
                  expandedFolders={expandedFolders}
                  isCollapsed={sectionsCollapsed.folders}
                  onToggleSection={() => toggleSection('folders')}
                  onToggleFolder={toggleFolder}
                  onFolderContextMenu={handleFolderContextMenu}
                  onNewFolder={() => setIsCreatingFolder(true)}
                  onNoteDrop={handleNoteDrop}
                  onFolderDrop={handleFolderDrop}
                  isNoteActive={isNoteActive}
                  onNoteClick={handleSidebarNoteClick}
                  onNoteSelectionClick={handleSelectionClick}
                  onNoteContextMenu={handleContextMenu}
                  getNoteTags={tagsEnabled ? getNoteTags : undefined}
                  onFolderReorder={isManualSort ? handleFolderReorder : undefined}
                  onNoteReorder={isManualSort ? handleNoteReorder : undefined}
                  isDragOverFoldersRoot={dnd.isDragOverFoldersRoot}
                  onFoldersRootDragEnter={dnd.onFoldersRootDragEnter}
                  onFoldersRootDragOver={dnd.onFoldersRootDragOver}
                  onFoldersRootDragLeave={dnd.onFoldersRootDragLeave}
                  onFoldersRootDrop={dnd.onFoldersRootDrop}
                  showShapeMarks={isIndex}
                />
              </div>
            )}

            <div
              className={isIndex ? 'index-card app-overlay-section' : 'index-card'}
              style={isIndex ? ({ '--index': 2 } as React.CSSProperties) : undefined}
            >
              <SidebarDailyList
                notes={dailyNotes}
                isCollapsed={sectionsCollapsed.daily}
                onToggleSection={() => toggleSection('daily')}
                onNoteClick={handleSidebarNoteClick}
                onNoteContextMenu={handleContextMenu}
                isNoteActive={isNoteActive}
                onOpenToday={handleTodayClick}
              />
            </div>

            {tagsEnabled && (
              <div
                className={isIndex ? 'index-card app-overlay-section' : 'index-card'}
                style={isIndex ? ({ '--index': 3 } as React.CSSProperties) : undefined}
              >
                <SidebarTagList
                  allTags={allTags}
                  selectedTag={selectedTag}
                  selectedTags={selectedTags}
                  tagSearchQuery={tagSearchQuery}
                  isCollapsed={sectionsCollapsed.tags}
                  onToggle={() => toggleSection('tags')}
                  onSelectTag={setSelectedTag}
                  onToggleTag={toggleTag}
                  onClearFilter={clearTagFilter}
                  onSearchChange={setTagSearchQuery}
                  onTagsChanged={refreshNotes}
                />
              </div>
            )}

            {isIndex && showBacklinksSection && (
              <div
                className="index-card app-overlay-section"
                style={{ '--index': 4 } as React.CSSProperties}
              >
                <BacklinksSection
                  notes={notes}
                  isCollapsed={sectionsCollapsed.backlinks}
                  onToggle={() => toggleSection('backlinks')}
                  onNoteClick={(note) => {
                    if (note.isLocked) {
                      handleUnlockNote(note);
                    } else {
                      loadNote(note);
                      onNavigate?.();
                    }
                  }}
                />
              </div>
            )}

            {!isIndex && showBacklinksSection && (
              <div className="index-card">
                <BacklinksSection
                  notes={notes}
                  isCollapsed={sectionsCollapsed.backlinks}
                  onToggle={() => toggleSection('backlinks')}
                  onNoteClick={(note) => {
                    if (note.isLocked) {
                      handleUnlockNote(note);
                    } else {
                      loadNote(note);
                      onNavigate?.();
                    }
                  }}
                />
              </div>
            )}
          </div>
        )}
      </div>

      {/* Bulk selection floating bar + its modals */}
      <BulkActionBar
        onMoveToFolder={() => setShowBulkMoveModal(true)}
        onTrash={() => setShowBulkTrashConfirm(true)}
        onExport={() => setShowBulkExportModal(true)}
      />

      <BulkExportModal isOpen={showBulkExportModal} onClose={() => setShowBulkExportModal(false)} />

      {showBulkMoveModal && (
        <MoveToFolderModal
          isOpen={showBulkMoveModal}
          onClose={() => setShowBulkMoveModal(false)}
          onSelect={handleBulkMoveSelect}
          folders={folders}
          bulkCount={useNoteSelectionStore.getState().selectedIds.size}
        />
      )}

      {showBulkTrashConfirm && (
        <div className="fixed inset-0 modal-backdrop-dark flex items-center justify-center z-[9999] modal-backdrop-enter">
          <div
            className="modal-elevated modal-content-enter p-6 max-w-sm mx-4"
            style={{ borderRadius: 'var(--radius-md)' }}
          >
            <div className="dialog-head">
              <h3 className="text-base font-semibold mb-2" style={{ color: 'var(--text-primary)' }}>
                Trash Notes
              </h3>
              <CloseButton onClick={() => setShowBulkTrashConfirm(false)} label="Close" />
            </div>
            <p className="text-sm mb-4" style={{ color: 'var(--text-secondary)' }}>
              Move {useNoteSelectionStore.getState().selectedIds.size} note
              {useNoteSelectionStore.getState().selectedIds.size === 1 ? '' : 's'} to trash? They
              will be kept for 7 days.
            </p>
            <div className="flex justify-end gap-2">
              <button onClick={() => setShowBulkTrashConfirm(false)} className="btn focus-ring">
                Cancel
              </button>
              <button onClick={handleBulkTrashConfirm} className="btn btn-danger focus-ring">
                Trash
              </button>
            </div>
          </div>
        </div>
      )}

      <SidebarFooter
        onToday={handleTodayClick}
        onNewNote={() => startNewNote()}
        onSettings={() => {
          setIsSettingsOpen(true);
          onNavigate?.();
        }}
        onTrash={(anchor) => setTrashPopoverAnchor((prev) => (prev ? null : anchor))}
      />

      {/* Trash popover + read-only preview modal */}
      <TrashPopover
        isOpen={trashPopoverAnchor !== null}
        anchor={trashPopoverAnchor}
        trashedNotes={trashedNotes}
        onClose={() => {
          if (!trashConfirm.isConfirming) setTrashPopoverAnchor(null);
        }}
        onRestore={restoreNote}
        onPermanentDelete={trashConfirm.confirmDelete}
        onEmptyTrash={trashConfirm.confirmEmpty}
        onPreview={(note) => setTrashPreviewNote(note)}
      />
      {/* Trash preview pulls in Tiptap + markdown-it + DOMPurify — only
          mount it when the user actually opens a trashed note. */}
      {trashPreviewNote && (
        <Suspense fallback={null}>
          <TrashPreviewModal
            note={trashPreviewNote}
            onClose={() => setTrashPreviewNote(null)}
            onRestore={restoreNote}
            onPermanentDelete={trashConfirm.confirmDelete}
          />
        </Suspense>
      )}
      {trashConfirm.dialog}
    </div>
  );
}
