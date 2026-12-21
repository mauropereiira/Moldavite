/**
 * Sidebar tag aggregation and filtering over unlocked note content.
 * Tags are cached by note path until its modification time changes or a save
 * or watcher event marks it stale (`markNoteTagsStale`), locked
 * notes and notes still in iCloud are never read (a read must not start a
 * download), and selected-tag filtering uses AND semantics while the tag
 * feature is enabled.
 */

import { useEffect, useMemo, useRef } from 'react';
import { normalizeTag, extractTags, readNoteSnapshot, noteFileBackendPath } from '@/lib';
import { isNotDownloadedError } from '@/lib/cloudNotes';
import { takeNoteTagsStale, useForgeStore, useSettingsStore, useTagStore } from '@/stores';
import type { NoteFile } from '@/types';

type TagCache = Map<string, { modifiedAt?: number; tags: string[] }>;
const scans = new WeakMap<Map<string, number>, { forge: string | null; cache: TagCache }>();

/**
 * Reads every unlocked note (results cached in-memory per path and modification time),
 * caches their extracted tags, keeps `useTagStore` in sync, and
 * exposes helpers for the sidebar to look up tags on a single note and
 * to filter a list of notes by the user's selected tag(s).
 */
export function useSidebarTags(notes: NoteFile[]) {
  const { tagsEnabled } = useSettingsStore();
  const { selectedTags, setAllTags, setSelectedTag } = useTagStore();

  const forge = useForgeStore((state) => state.active);
  const refreshHashes = useRef(new WeakMap<string[], string>());
  const cache = useMemo<TagCache>(() => {
    const scan = scans.get(useTagStore.getState().allTags);
    return scan?.forge === forge ? scan.cache : new Map();
  }, [forge]);
  const readablePaths = useMemo(
    () =>
      new Set(
        !tagsEnabled
          ? []
          : notes.filter((note) => !note.isLocked && !note.notDownloaded).map((note) => note.path)
      ),
    [notes, tagsEnabled]
  );

  const getNoteTags = (notePath: string): string[] =>
    readablePaths.has(notePath) ? (cache.get(notePath)?.tags ?? []) : [];

  // Aggregate tags from all notes (only when tags are enabled).
  useEffect(() => {
    if (!tagsEnabled) {
      cache.clear();
      setAllTags(new Map());
      setSelectedTag(null);
      return;
    }

    let cancelled = false;

    const run = async () => {
      const tags = new Map<string, number>();
      scans.set(useTagStore.getState().allTags, { forge, cache });
      for (const path of cache.keys()) {
        if (!readablePaths.has(path)) cache.delete(path);
      }
      for (const note of notes) {
        if (cancelled) return;
        if (!readablePaths.has(note.path)) continue;
        const cached = cache.get(note.path);
        let noteTags = cached?.tags;
        if (takeNoteTagsStale(note.path) || !noteTags || cached?.modifiedAt !== note.modifiedAt) {
          cache.delete(note.path);
          try {
            // Snapshot read: tag scanning must not adopt the note's save
            // baseline, or a later save could overwrite an external edit
            // without preserving it as a conflict copy.
            const snapshot = await readNoteSnapshot(
              noteFileBackendPath(note),
              note.isDaily || false,
              note.isWeekly || false
            );
            if (cancelled) return;
            noteTags =
              cached &&
              snapshot.contentHash &&
              refreshHashes.current.get(cached.tags) === snapshot.contentHash
                ? cached.tags
                : extractTags(snapshot.content);
            if (cached) refreshHashes.current.set(noteTags, snapshot.contentHash);
            cache.set(note.path, { modifiedAt: note.modifiedAt, tags: noteTags });
          } catch (error) {
            if (isNotDownloadedError(error)) continue;
            console.error('[Sidebar] Failed to read note for tags:', note.name);
            noteTags = [];
          }
        }
        for (const tag of noteTags) {
          tags.set(tag, (tags.get(tag) ?? 0) + 1);
        }
      }
      if (cancelled) return;
      scans.set(tags, { forge, cache });
      setAllTags(tags);
      // Only a finished scan can say a tag is gone; earlier, a tag just tapped would be cleared.
      const { selectedTag } = useTagStore.getState();
      if (selectedTag && !tags.has(selectedTag)) setSelectedTag(null);
    };

    run();
    // A slower scan of an older note list must not overwrite a newer result.
    return () => {
      cancelled = true;
    };
  }, [cache, forge, notes, readablePaths, setAllTags, setSelectedTag, tagsEnabled]);

  // Filter notes by the user's selected-tag set (AND semantics).
  // Not wrapped in useMemo — React Compiler handles the equivalent
  // caching and manual memoization interferes with its analysis.
  const filterByTag = (list: NoteFile[]): NoteFile[] => {
    if (selectedTags.length === 0) return list;
    return list.filter((note) => {
      const tags = getNoteTags(note.path);
      return selectedTags.every((tag) => tags.includes(normalizeTag(tag)));
    });
  };

  return { getNoteTags, filterByTag };
}
