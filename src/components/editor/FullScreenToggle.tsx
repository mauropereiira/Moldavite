import { ChevronsLeft, ChevronsRight } from 'lucide-react';
import { useSettingsStore } from '@/stores';
import { isMobilePlatform } from '@/lib/platform';

/**
 * iPhone and iPad: folds the rail (and a pinned Index) away so the note has
 * the whole window, and brings them back. It sits in the same corner in both
 * states, at the rail's end of the top bar, and the choice is remembered.
 */
export function FullScreenToggle() {
  const folded = useSettingsStore((state) => state.noteFullScreen);
  const side = useSettingsStore((state) => state.iconRailSide);
  if (!isMobilePlatform()) return null;
  const towardsRail = side === 'left' ? ChevronsLeft : ChevronsRight;
  const awayFromRail = side === 'left' ? ChevronsRight : ChevronsLeft;
  const Icon = folded ? awayFromRail : towardsRail;
  return (
    <button
      type="button"
      className="note-fullscreen-toggle"
      data-side={side}
      aria-label={folded ? 'Show sidebar' : 'Hide sidebar'}
      onPointerDown={(event) => event.preventDefault()}
      onMouseDown={(event) => event.preventDefault()}
      onClick={() => useSettingsStore.setState({ noteFullScreen: !folded })}
    >
      <Icon aria-hidden="true" width={18} height={18} strokeWidth={1.5} />
    </button>
  );
}
