const ENABLED = ':not(:disabled):not([aria-disabled="true"])';
const ITEM = ['[role="menuitem"]', '[aria-haspopup] button', 'button[aria-haspopup]']
  .map((selector) => selector + ENABLED)
  .join(', ');

/**
 * The enabled items of `menu` itself: its own choices and the rows that open
 * a menu nested in it, leaving out that nested menu's items.
 */
export function menuItems(menu: HTMLElement): HTMLElement[] {
  return Array.from(menu.querySelectorAll<HTMLElement>(ITEM))
    .filter((item) => item.closest('[role="menu"]') === menu)
    .sort((a, b) => (a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING ? -1 : 1));
}

/** Moves focus for an arrow, Home or End key. Returns whether the key was one of those. */
export function moveMenuFocus(menu: HTMLElement, key: string): boolean {
  if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(key)) return false;
  const items = menuItems(menu);
  if (items.length === 0) return true;
  const current = items.indexOf(document.activeElement as HTMLElement);
  const last = items.length - 1;
  const next =
    key === 'Home'
      ? 0
      : key === 'End'
        ? last
        : key === 'ArrowDown'
          ? current >= last
            ? 0
            : current + 1
          : current <= 0
            ? last
            : current - 1;
  items[next].focus();
  return true;
}
