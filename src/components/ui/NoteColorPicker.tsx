import { useState, useRef, useEffect } from 'react';
import { Palette, Check } from 'lucide-react';
import { applyImpactOrigin, captureImpactOrigin } from '@/lib/impactOrigin';
import { useCloseMenus } from './Dropdown';

/**
 * Each colour is a hue, not a finished background: the page is that hue washed
 * into the current theme's paper, so a tinted note belongs to whichever preset
 * and mode is showing instead of staying a cream page inside a blue app.
 *
 * `light` and `dark` are that wash over the Cream paper, worked out ahead of
 * time for a WebKit without `color-mix()` (macOS 10.15), which would otherwise
 * drop the colour altogether.
 */
export const NOTE_COLORS = [
  { id: 'default', name: 'Default', tint: null },
  { id: 'crystal', name: 'Crystal', tint: '#459a99', light: '#e5efe9', dark: '#202a24' },
  { id: 'moss', name: 'Moss', tint: '#459a80', light: '#e5efe5', dark: '#202a21' },
  { id: 'fern', name: 'Fern', tint: '#459d87', light: '#e5f0e6', dark: '#202b22' },
  { id: 'forest', name: 'Forest', tint: '#328b80', light: '#e2ede5', dark: '#1d2821' },
  { id: 'amber', name: 'Amber', tint: '#9c8e61', light: '#f1ede1', dark: '#2c291c' },
  { id: 'gold', name: 'Gold', tint: '#a99a6e', light: '#f3efe3', dark: '#2e2a1e' },
  { id: 'honey', name: 'Honey', tint: '#ac9a67', light: '#f3efe2', dark: '#2e2a1d' },
  { id: 'bronze', name: 'Bronze', tint: '#968174', light: '#f0ece4', dark: '#2b271f' },
  { id: 'earth', name: 'Earth', tint: '#907e87', light: '#efebe6', dark: '#2b2622' },
  { id: 'stone', name: 'Stone', tint: '#837e93', light: '#eeebe8', dark: '#292623' },
  { id: 'clay', name: 'Clay', tint: '#967b87', light: '#f0ebe6', dark: '#2b2622' },
  { id: 'cosmos', name: 'Cosmos', tint: '#5168b9', light: '#e7e8ed', dark: '#222329' },
  { id: 'nebula', name: 'Nebula', tint: '#6462bf', light: '#e9e7ee', dark: '#242229' },
  { id: 'midnight', name: 'Midnight', tint: '#3e5599', light: '#e4e5e9', dark: '#1f2124' },
] as const;

const NOTE_TINT_CLASS = 'note-tinted';

export type NoteColorId = (typeof NOTE_COLORS)[number]['id'];

interface NoteColorPickerProps {
  currentColorId: NoteColorId;
  onColorChange: (colorId: NoteColorId) => void;
  /** Unused: a colour now follows the theme by itself. Kept for existing callers. */
  isDark?: boolean;
  openDirection?: 'up' | 'down';
}

export function NoteColorPicker({
  currentColorId,
  onColorChange,
  openDirection = 'down',
}: NoteColorPickerProps) {
  const [isOpen, setIsOpen] = useState(false);
  const containerRef = useRef<HTMLDivElement>(null);
  const buttonRef = useRef<HTMLButtonElement>(null);
  const closeMenus = useCloseMenus();

  useEffect(() => {
    const handleClickOutside = (e: MouseEvent) => {
      if (containerRef.current && !containerRef.current.contains(e.target as Node)) {
        setIsOpen(false);
      }
    };

    if (isOpen) {
      document.addEventListener('mousedown', handleClickOutside);
      return () => document.removeEventListener('mousedown', handleClickOutside);
    }
  }, [isOpen]);

  useEffect(() => {
    // Marked handled so the window's Esc handler leaves the open note alone.
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        if (containerRef.current?.contains(document.activeElement)) buttonRef.current?.focus();
        setIsOpen(false);
      }
    };

    if (isOpen) {
      document.addEventListener('keydown', handleKeyDown);
      return () => document.removeEventListener('keydown', handleKeyDown);
    }
  }, [isOpen]);

  const currentColor = NOTE_COLORS.find((c) => c.id === currentColorId) || NOTE_COLORS[0];

  return (
    <div ref={containerRef} className="relative">
      <button
        ref={buttonRef}
        onClick={(event) => {
          if (!isOpen) captureImpactOrigin(event.currentTarget);
          setIsOpen(!isOpen);
        }}
        className="toolbar-button"
        title="Note background color"
        aria-label="Change note background color"
        aria-haspopup="true"
        aria-expanded={isOpen}
      >
        <Palette className="w-4 h-4" />
      </button>

      {isOpen && (
        <div
          ref={applyImpactOrigin}
          className={`absolute ${openDirection === 'up' ? 'bottom-full mb-2' : 'top-full mt-2'} right-0 p-3 z-50 w-64 modal-content-enter impact-surface`}
          style={{
            backgroundColor: 'var(--bg-elevated)',
            border: '1px solid var(--border-default)',
            borderRadius: 'var(--radius-md)',
          }}
        >
          <div className="section-header mb-2">Note Background</div>

          <div className="grid grid-cols-5 gap-1.5">
            {NOTE_COLORS.map((color) => {
              const isSelected = currentColorId === color.id;
              const isDefault = color.tint === null;
              const swatch = getNoteTint(color.id);

              return (
                <button
                  key={color.id}
                  onClick={() => {
                    onColorChange(color.id);
                    buttonRef.current?.focus();
                    setIsOpen(false);
                    closeMenus?.();
                  }}
                  className={`relative w-9 h-9 transition-all ${swatch?.className ?? ''}`}
                  style={{
                    borderRadius: 'var(--radius-sm)',
                    border: isSelected
                      ? '2px solid var(--accent-primary)'
                      : '1px solid var(--border-default)',
                    ...(swatch?.style ?? { backgroundColor: 'var(--bg-inset)' }),
                  }}
                  title={color.name}
                  aria-label={color.name}
                >
                  {isSelected && (
                    <Check
                      className="w-3 h-3 absolute inset-0 m-auto"
                      style={{ color: 'var(--accent-primary)' }}
                    />
                  )}
                  {isDefault && !isSelected && (
                    <span
                      className="absolute inset-0 flex items-center justify-center text-[10px]"
                      style={{ color: 'var(--text-muted)' }}
                    >
                      ∅
                    </span>
                  )}
                </button>
              );
            })}
          </div>

          <div className="mt-2 pt-2" style={{ borderTop: '1px solid var(--border-muted)' }}>
            <p className="text-xs text-center" style={{ color: 'var(--text-muted)' }}>
              {currentColor.name}
            </p>
          </div>
        </div>
      )}
    </div>
  );
}

/**
 * The class and custom properties that colour a surface. The background itself
 * is set by `.note-tinted` in index.css, because an inline style cannot carry
 * a fallback for a WebKit without `color-mix()`.
 */
export function getNoteTint(
  colorId: NoteColorId
): { className: string; style: React.CSSProperties } | undefined {
  const color = NOTE_COLORS.find((c) => c.id === colorId);
  if (!color || color.tint === null) return undefined;
  return {
    className: NOTE_TINT_CLASS,
    style: {
      '--note-tint': color.tint,
      '--note-fallback-light': color.light,
      '--note-fallback-dark': color.dark,
    } as React.CSSProperties,
  };
}
