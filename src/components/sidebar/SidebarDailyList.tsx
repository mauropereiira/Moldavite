import { SidebarSection } from './SidebarSection';
import { DraggableNoteItem } from './DraggableNoteItem';
import type { NoteFile } from '@/types';

interface SidebarDailyListProps {
  notes: NoteFile[];
  isCollapsed: boolean;
  onToggleSection: () => void;
  onNoteClick: (note: NoteFile, e: React.MouseEvent) => void;
  onNoteContextMenu: (note: NoteFile, e: React.MouseEvent) => void;
  isNoteActive: (note: NoteFile) => boolean;
  /** Callback when the user clicks the "Today" shortcut in the section header */
  onOpenToday: () => void;
}

/**
 * The "Daily" sidebar section — shows daily notes sorted newest first.
 * Click the small "Today" affordance in the header to jump to today's note.
 */
export function SidebarDailyList({
  notes,
  isCollapsed,
  onToggleSection,
  onNoteClick,
  onNoteContextMenu,
  isNoteActive,
  onOpenToday,
}: SidebarDailyListProps) {
  const sorted = isCollapsed
    ? []
    : [...notes].sort((a, b) => {
        const ad = a.date ?? a.name;
        const bd = b.date ?? b.name;
        return bd.localeCompare(ad);
      });

  return (
    <SidebarSection
      title="Daily"
      isCollapsed={isCollapsed}
      onToggle={onToggleSection}
      count={notes.length}
      rightAction={
        <button
          onClick={onOpenToday}
          className="p-1 transition-colors text-[10px] font-semibold uppercase tracking-wide"
          style={{ color: 'var(--text-muted)' }}
          onMouseEnter={(e) => (e.currentTarget.style.color = 'var(--text-primary)')}
          onMouseLeave={(e) => (e.currentTarget.style.color = 'var(--text-muted)')}
          title="Open today's daily note"
        >
          Today
        </button>
      }
    >
      <div className="px-3 min-h-[20px]">
        {isCollapsed ? null : sorted.length === 0 ? (
          <div className="px-3 py-2 text-xs" style={{ color: 'var(--text-muted)' }}>
            No daily notes yet. Today starts one.
          </div>
        ) : (
          sorted.map((note, index) => (
            <DraggableNoteItem
              key={note.path}
              note={note}
              isActive={isNoteActive(note)}
              onClick={onNoteClick}
              onContextMenu={onNoteContextMenu}
              index={index}
            />
          ))
        )}
      </div>
    </SidebarSection>
  );
}
