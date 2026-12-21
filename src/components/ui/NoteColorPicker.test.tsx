import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { NOTE_COLORS, NoteColorPicker, getNoteBackgroundColor } from './NoteColorPicker';

describe('note colours', () => {
  it("washes each hue into the current theme's paper instead of fixing a cream or ink page", () => {
    for (const color of NOTE_COLORS) {
      const background = getNoteBackgroundColor(color.id);
      if (color.id === 'default') {
        expect(background).toBeUndefined();
        continue;
      }
      expect(background, color.id).toMatch(
        /^color-mix\(in srgb, #[0-9a-f]{6} \d+%, var\(--bg-editor\)\)$/
      );
    }
  });

  it('gives the same answer in light and dark, since the paper token carries the mode', () => {
    expect(getNoteBackgroundColor('honey', true)).toBe(getNoteBackgroundColor('honey', false));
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
  it('is labelled in US spelling and shows each swatch as it will look on this theme', () => {
    render(<NoteColorPicker currentColorId="default" onColorChange={vi.fn()} />);

    fireEvent.click(screen.getByRole('button', { name: 'Change note background color' }));

    expect(screen.getByRole('button', { name: 'Honey' }).style.backgroundColor).toBe(
      getNoteBackgroundColor('honey')
    );
  });
});
