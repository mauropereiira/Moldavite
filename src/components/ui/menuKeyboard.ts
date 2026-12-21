const ITEM = '[role="menuitem"]:not(:disabled):not([aria-disabled="true"])';

/** The enabled items of `menu` itself, leaving out those of a menu nested in it. */
export function menuItems(menu: HTMLElement): HTMLElement[] {
  return Array.from(menu.querySelectorAll<HTMLElement>(ITEM)).filter(
    (item) => item.closest('[role="menu"]') === menu
  );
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
