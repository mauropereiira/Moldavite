import { useMemo } from 'react';
import { useShallow } from 'zustand/react/shallow';
import { CollapsibleSection } from './CollapsibleSection';
import { useNoteStore } from '@/stores';
import { useBacklinks } from '@/hooks/useBacklinks';
import { noteNameToFilename, normalizeNoteName } from '@/lib';
import type { NoteFile } from '@/types';
import { SignatureEmptyState } from '@/components/ui/SignatureMark';
import { isLooseId } from '@/lib/looseId';

interface BacklinksSectionProps {
  notes: NoteFile[];
  isCollapsed: boolean;
  onToggle: () => void;
  onNoteClick: (note: NoteFile) => void;
}

/**
 * Sidebar section showing notes that link to the current note.
 */
export function BacklinksSection({
  notes,
  isCollapsed,
  onToggle,
  onNoteClick,
}: BacklinksSectionProps) {
  // Only id (presence) and title (backlink matching) are read, so a
  // content-only edit in the editor does not re-render this section.
  const { currentNoteId, currentNoteTitle } = useNoteStore(
    useShallow((state) => ({
      currentNoteId: state.currentNote?.id ?? null,
      currentNoteTitle:
        state.currentNote && !isLooseId(state.currentNote.id) ? state.currentNote.title : null,
    }))
  );
  const filename = currentNoteTitle ? currentNoteId?.split('/').pop() || null : null;
  const alias = currentNoteTitle ? noteNameToFilename(currentNoteTitle) : null;
  const indexed = useBacklinks(filename, notes);
  const aliased = useBacklinks(alias !== filename ? alias : null, notes);
  const backlinks = useMemo(() => {
    if (!currentNoteTitle) return [];
    const paths = new Set<string>();
    for (const link of indexed.backlinks ?? []) paths.add(link.fromPath);
    for (const link of aliased.backlinks ?? []) paths.add(link.fromPath);
    if (!paths.size) return [];
    const target = normalizeNoteName(currentNoteTitle);
    return notes
      .filter(
        (note) =>
          paths.has(note.path) &&
          !note.isLocked &&
          !note.notDownloaded &&
          note.path !== currentNoteId &&
          normalizeNoteName(note.name) !== target
      )
      .map((note) => ({ note, name: note.name.replace(/\.md$/i, '') }))
      .sort((a, b) => {
        if (a.note.isDaily !== b.note.isDaily) return a.note.isDaily ? -1 : 1;
        return a.note.isDaily ? b.name.localeCompare(a.name) : a.name.localeCompare(b.name);
      });
  }, [notes, currentNoteId, currentNoteTitle, indexed.backlinks, aliased.backlinks]);
  const isLoading = !backlinks.length && (indexed.loading || aliased.loading);

  if (!currentNoteId) {
    return null;
  }

  return (
    <CollapsibleSection
      title="Backlinks"
      isCollapsed={isCollapsed}
      onToggle={onToggle}
      count={backlinks.length}
    >
      <div className="px-3">
        {isLoading ? (
          <div className="py-2 text-xs" style={{ color: 'var(--text-muted)' }}>
            Scanning notes...
          </div>
        ) : backlinks.length === 0 ? (
          <SignatureEmptyState className="px-3 py-2 text-xs">
            <span>No backlinks yet.</span>
          </SignatureEmptyState>
        ) : (
          backlinks.map(({ note, name }) => (
            <button
              key={note.path}
              onClick={() => onNoteClick(note)}
              className="sidebar-item sidebar-item-animated w-full px-3 py-1.5 text-sm text-left"
            >
              <span className="truncate">{name}</span>
            </button>
          ))
        )}
      </div>
    </CollapsibleSection>
  );
}
