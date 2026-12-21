/**
 * Keeps the iOS keyboard down for an editable element with `inputmode="none"`.
 *
 * More than one thing wants it down at once (a tapped image, a note that is
 * only being read), so each holds it under its own name and the attribute
 * stays until the last one lets go.
 */
const holds = new WeakMap<HTMLElement, Set<string>>();

export function holdKeyboardDown(element: HTMLElement, reason: string, down: boolean): void {
  const reasons = holds.get(element) ?? new Set<string>();
  holds.set(element, reasons);
  if (down) reasons.add(reason);
  else reasons.delete(reason);
  if (reasons.size > 0) element.setAttribute('inputmode', 'none');
  else element.removeAttribute('inputmode');
}
