import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import process from 'node:process';
import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { NOTE_COLORS, NoteColorPicker, getNoteTint } from './NoteColorPicker';

const CSS = readFileSync(join(process.cwd(), 'src/index.css'), 'utf8');
const paperOf = (selector: string) => {
  const start = CSS.indexOf(`\n${selector} {`);
  return (
    /--bg-editor:\s*(#[0-9a-f]{6});/.exec(CSS.slice(start, CSS.indexOf('\n}', start)))?.[1] ?? ''
  );
};
const channels = (hex: string) => [1, 3, 5].map((at) => parseInt(hex.slice(at, at + 2), 16));
const washed = (tint: string, paper: string, strength: number) =>
  '#' +
  channels(tint)
    .map((c, i) => Math.round(c * strength + channels(paper)[i] * (1 - strength)))
    .map((c) => c.toString(16).padStart(2, '0'))
    .join('');

describe('note colours', () => {
  it('carries a plain hex page for light and for dark with every colour, for a WebKit without color-mix', () => {
    const light = paperOf(':root');
    const dark = paperOf('.dark');
    expect(light).toMatch(/^#[0-9a-f]{6}$/);
    expect(dark).toMatch(/^#[0-9a-f]{6}$/);

    const tinted = NOTE_COLORS.filter((color) => color.tint !== null);
    expect(tinted).toHaveLength(14);
    for (const color of tinted) {
      const style = getNoteTint(color.id)?.style as Record<string, string>;
      expect(style['--note-fallback-light'], color.id).toBe(washed(color.tint, light, 0.14));
      expect(style['--note-fallback-dark'], color.id).toBe(washed(color.tint, dark, 0.14));
      expect(style['--note-tint'], color.id).toBe(color.tint);
    }
  });

  it('never puts color-mix in an inline style, where an older WebKit drops the whole background', () => {
    for (const color of NOTE_COLORS) {
      const tint = getNoteTint(color.id);
      if (color.id === 'default') {
        expect(tint).toBeUndefined();
        continue;
      }
      expect(tint?.className).toBe('note-tinted');
      expect(JSON.stringify(tint?.style)).not.toContain('color-mix');
      expect(tint?.style).not.toHaveProperty('backgroundColor');
    }
  });

  it('keeps every stored colour id', () => {
    expect(NOTE_COLORS.map((color) => color.id)).toEqual([
      'default',
      'crystal',
      'moss',
      'fern',
      'forest',
      'amber',
      'gold',
      'honey',
      'bronze',
      'earth',
      'stone',
      'clay',
      'cosmos',
      'nebula',
      'midnight',
    ]);
  });
});

describe('NoteColorPicker', () => {
  it('hands the focus back to its button once a colour is chosen from the keyboard', () => {
    render(<NoteColorPicker currentColorId="default" onColorChange={vi.fn()} />);
    const trigger = screen.getByRole('button', { name: 'Change note background color' });
    fireEvent.click(trigger);
    const swatch = screen.getByRole('button', { name: 'Moss' });
    swatch.focus();

    fireEvent.click(swatch);

    expect(trigger).toHaveFocus();
  });

  it('is labelled in US spelling and shows each swatch as it will look on this theme', () => {
    render(<NoteColorPicker currentColorId="default" onColorChange={vi.fn()} />);

    fireEvent.click(screen.getByRole('button', { name: 'Change note background color' }));

    const honey = screen.getByRole('button', { name: 'Honey' });
    expect(honey).toHaveClass('note-tinted');
    expect(honey.style.getPropertyValue('--note-tint')).toBe(
      NOTE_COLORS.find((color) => color.id === 'honey')?.tint
    );
    expect(honey.style.getPropertyValue('--note-fallback-light')).toMatch(/^#[0-9a-f]{6}$/);
    expect(honey.style.backgroundColor).toBe('');
    expect(screen.getByRole('button', { name: 'Default' })).not.toHaveClass('note-tinted');
  });
});
