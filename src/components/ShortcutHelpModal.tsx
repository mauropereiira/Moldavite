import { useEffect, useMemo, useState } from 'react';
import { createPortal } from 'react-dom';
import {
  SHORTCUTS,
  CATEGORY_LABELS,
  CATEGORY_ORDER,
  formatShortcut,
  isPrimaryModifier,
  type Shortcut,
  type ShortcutCategory,
} from '@/lib/shortcuts';
import { CloseButton } from '@/components/ui/CloseButton';

/** Handled by the webview itself, so these are not in the shortcut registry. */
const ZOOM_SHORTCUTS = [
  { id: 'zoomIn', keys: ['⌘', '+'], description: 'Zoom in' },
  { id: 'zoomOut', keys: ['⌘', '-'], description: 'Zoom out' },
  { id: 'zoomReset', keys: ['⌘', '0'], description: 'Actual size' },
];

interface ShortcutHelpModalProps {
  isOpen: boolean;
  onClose: () => void;
}

/**
 * Self-contained host for the shortcut help modal. Listens globally for
 * Cmd+/ (and Cmd+?) and toggles the modal. Mount once near the app root.
 *
 * We keep the listener here rather than in `useKeyboardShortcuts` because
 * that hook is owned by the editor tree, which isn't always mounted; the
 * help shortcut should be available anywhere.
 */
export function ShortcutHelpHost() {
  const [isOpen, setIsOpen] = useState(false);

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      const isMod = isPrimaryModifier(e);
      const key = e.key.toLowerCase();
      if (isMod && (key === '/' || key === '?')) {
        e.preventDefault();
        setIsOpen((prev) => !prev);
      }
    };
    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, []);

  return <ShortcutHelpModal isOpen={isOpen} onClose={() => setIsOpen(false)} />;
}

/** Open the sheet from a button: the host owns its state and answers ⌘/. */
export function openShortcutHelp() {
  window.dispatchEvent(new KeyboardEvent('keydown', { key: '/', metaKey: true, ctrlKey: true }));
}

/**
 * Displays every shortcut registered in `src/lib/shortcuts.ts`, grouped by
 * category. Triggered by the `shortcutHelp` shortcut (Cmd+/ or Cmd+?).
 *
 * The modal renders shortcuts as discrete key caps for readability.
 */
export function ShortcutHelpModal({ isOpen, onClose }: ShortcutHelpModalProps) {
  useEffect(() => {
    if (!isOpen) return;
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, [isOpen, onClose]);

  const sections = useMemo(() => {
    const byCategory = new Map<ShortcutCategory, Shortcut[]>();
    for (const s of SHORTCUTS) {
      const list = byCategory.get(s.category) ?? [];
      list.push(s);
      byCategory.set(s.category, list);
    }
    return [
      ...CATEGORY_ORDER.map((category) => ({
        label: CATEGORY_LABELS[category],
        items: byCategory.get(category) ?? [],
      })),
      { label: 'View', items: ZOOM_SHORTCUTS },
    ].filter((section) => section.items.length > 0);
  }, []);

  if (!isOpen) return null;

  return createPortal(
    <div
      className="fixed inset-0 modal-backdrop-dark flex items-center justify-center z-[9999] modal-backdrop-enter"
      onClick={(e) => e.target === e.currentTarget && onClose()}
      role="dialog"
      aria-modal="true"
      aria-labelledby="shortcut-help-title"
    >
      <div
        className="w-full max-w-2xl mx-4 max-h-[80vh] flex flex-col modal-elevated modal-content-enter"
        style={{ borderRadius: 'var(--radius-md)' }}
      >
        <div
          className="flex items-center justify-between px-6 py-4"
          style={{ borderBottom: '1px solid var(--border-default)' }}
        >
          <h2
            id="shortcut-help-title"
            className="text-lg font-semibold"
            style={{ color: 'var(--text-primary)' }}
          >
            Keyboard Shortcuts
          </h2>
          <CloseButton onClick={onClose} label="Close shortcut help" />
        </div>

        <div className="flex-1 overflow-y-auto p-6 space-y-6">
          {sections.map(({ label, items }) => {
            return (
              <section key={label}>
                <h3
                  className="text-xs uppercase tracking-wider font-semibold mb-3"
                  style={{ color: 'var(--text-tertiary)' }}
                >
                  {label}
                </h3>
                <ul className="space-y-2">
                  {items.map((s) => (
                    <li key={s.id} className="flex items-center justify-between gap-4 py-1.5">
                      <span className="text-sm" style={{ color: 'var(--text-secondary)' }}>
                        {s.description}
                      </span>
                      <kbd
                        className="px-2 py-0.5 text-xs font-mono font-medium flex-shrink-0"
                        style={{
                          backgroundColor: 'var(--bg-elevated)',
                          border: '1px solid var(--border-default)',
                          borderRadius: 'var(--radius-sm)',
                          color: 'var(--text-primary)',
                          minWidth: '1.5rem',
                          textAlign: 'center',
                        }}
                      >
                        {formatShortcut(s.keys)}
                      </kbd>
                    </li>
                  ))}
                </ul>
              </section>
            );
          })}
        </div>
      </div>
    </div>,
    document.body
  );
}
