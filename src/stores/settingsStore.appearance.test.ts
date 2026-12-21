import { afterEach, describe, expect, it } from 'vitest';
import { applyEditorWidth, applyFontFamily, type EditorWidth } from './settingsStore';

const root = document.documentElement;

afterEach(() => {
  root.style.removeProperty('--editor-measure');
  root.style.removeProperty('--editor-font-family');
});

describe('applyEditorWidth', () => {
  const measure = (width: EditorWidth) => {
    applyEditorWidth(width);
    return root.style.getPropertyValue('--editor-measure');
  };

  it('never subtracts a margin of its own, so a wider setting is never the narrower column', () => {
    for (const width of ['narrow', 'medium', 'wide', 'full'] as const) {
      expect(measure(width), width).not.toContain('calc(');
      expect(measure(width), width).toContain('100%');
    }
  });

  it('orders the caps narrow, medium, wide and stops Wide at 110 characters', () => {
    const cap = (width: EditorWidth) => Number(/min\((\d+)ch/.exec(measure(width))?.[1]);
    expect(cap('narrow')).toBeLessThan(cap('medium'));
    expect(cap('medium')).toBeLessThan(cap('wide'));
    expect(cap('wide')).toBe(110);
    expect(measure('full')).toBe('100%');
  });
});

describe('applyFontFamily', () => {
  const stack = (family: Parameters<typeof applyFontFamily>[0]) => {
    applyFontFamily(family);
    return root.style.getPropertyValue('--editor-font-family');
  };

  it('offers the bundled Geist face through the app font token', () => {
    expect(stack('geist')).toBe('var(--font-sans)');
  });

  it('names a system face for Windows and Linux before the generic family', () => {
    const system = stack('system-sans');
    expect(system).toContain('"Segoe UI"');
    expect(system).toContain('Cantarell');
    expect(system).toContain('"Noto Sans"');
    expect(system.trim().endsWith('sans-serif')).toBe(true);
  });
});
