/** WCAG contrast of the colour tokens in index.css, computed for every theme. */

import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import process from 'node:process';
import { describe, expect, it } from 'vitest';

type Rgb = [number, number, number];

const CSS = readFileSync(join(process.cwd(), 'src/index.css'), 'utf8');
const PRESETS = ['sage', 'slate', 'clay', 'plum', 'graphite', 'autumn', 'winter'];
const SURFACES = ['--bg-editor', '--bg-base', '--bg-sidebar', '--bg-inset'];

const PICKER = readFileSync(join(process.cwd(), 'src/components/ui/NoteColorPicker.tsx'), 'utf8');
const NOTE_TINTS = [...PICKER.matchAll(/id: '(\w+)', name: '\w+', tint: '(#[0-9a-f]{6})'/g)].map(
  (m) => ({ id: m[1], tint: m[2] })
);
const TINT_STRENGTH = Number(/var\(--note-tint\) (\d+)%, var\(--bg-editor\)/.exec(CSS)?.[1]) / 100;

function block(selector: string): Record<string, string> {
  const start = CSS.indexOf(`\n${selector} {`);
  expect(start, `missing block ${selector}`).toBeGreaterThanOrEqual(0);
  const body = CSS.slice(start, CSS.indexOf('\n}', start));
  return Object.fromEntries(
    [...body.matchAll(/(--[a-z0-9-]+):\s*([^;]+);/g)].map((m) => [m[1], m[2].trim()])
  );
}

function sharedToken(listEndsWith: string, name: string): string {
  const end = CSS.indexOf(`${listEndsWith} {\n  --bg-card`);
  expect(end, `missing shared block ending ${listEndsWith}`).toBeGreaterThanOrEqual(0);
  const body = CSS.slice(end, CSS.indexOf('\n}', end));
  const value = new RegExp(`${name}:\\s*([^;]+);`).exec(body)?.[1];
  expect(value, name).toBeDefined();
  return value as string;
}

const light = block(':root');
const dark = { ...light, ...block('.dark') };
const themes: Array<{ name: string; isDark: boolean; tokens: Record<string, string> }> = [
  { name: 'cream light', isDark: false, tokens: light },
  { name: 'cream dark', isDark: true, tokens: dark },
  ...PRESETS.flatMap((id) => [
    {
      name: `${id} light`,
      isDark: false,
      tokens: { ...light, ...block(`:root[data-theme='${id}']`) },
    },
    {
      name: `${id} dark`,
      isDark: true,
      tokens: { ...dark, ...block(`:root[data-theme='${id}'].dark`) },
    },
  ]),
];

const controlBorder = {
  light: sharedToken(":root[data-theme='winter']", '--border-control'),
  dark: sharedToken(":root[data-theme='winter'].dark", '--border-control'),
};

function hex(value: string): Rgb {
  const m = /^#([0-9a-f]{6})$/i.exec(value);
  if (!m) throw new Error(`not a hex colour: ${value}`);
  const n = parseInt(m[1], 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

/** Resolves a hex, an rgba() or a `color-mix()` of a token with transparent over `ground`. */
function over(value: string, ground: Rgb, tokens: Record<string, string>): Rgb {
  let color: Rgb;
  let alpha = 1;
  const rgba = /^rgba\((\d+),\s*(\d+),\s*(\d+),\s*([\d.]+)\)$/.exec(value);
  const mix = /^color-mix\(in srgb, var\((--[a-z-]+)\) (\d+)%, transparent\)$/.exec(value);
  if (rgba) {
    color = [Number(rgba[1]), Number(rgba[2]), Number(rgba[3])];
    alpha = Number(rgba[4]);
  } else if (mix) {
    color = hex(tokens[mix[1]]);
    alpha = Number(mix[2]) / 100;
  } else {
    color = hex(value);
  }
  return color.map((c, i) => Math.round(c * alpha + ground[i] * (1 - alpha))) as Rgb;
}

function luminance([r, g, b]: Rgb): number {
  const f = (c: number) => {
    const s = c / 255;
    return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b);
}

function contrast(a: Rgb, b: Rgb): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

function alphaOf(value: string): number {
  return Number(/([\d.]+)\)$/.exec(value)?.[1]);
}

describe.each(themes)('$name', ({ isDark, tokens }) => {
  const on = (name: string, surface: string) => {
    const ground = hex(tokens[surface]);
    return contrast(over(tokens[name], ground, tokens), ground);
  };

  it('keeps every text step readable on every surface', () => {
    for (const surface of SURFACES) {
      for (const name of ['--text-secondary', '--text-tertiary', '--text-muted']) {
        expect(on(name, surface), `${name} on ${surface}`).toBeGreaterThanOrEqual(4.5);
      }
    }
  });

  it('keeps text and status colours readable on the paper of a note in every colour', () => {
    expect(NOTE_TINTS).toHaveLength(14);
    expect(TINT_STRENGTH).toBeGreaterThan(0);
    const paper = hex(tokens['--bg-editor']);
    for (const { id, tint } of NOTE_TINTS) {
      const ground = hex(tint).map((c, i) =>
        Math.round(c * TINT_STRENGTH + paper[i] * (1 - TINT_STRENGTH))
      ) as Rgb;
      for (const name of [
        '--text-secondary',
        '--text-tertiary',
        '--text-muted',
        '--error',
        '--status-error',
        '--warning',
        '--success',
      ]) {
        expect(
          contrast(over(tokens[name], ground, tokens), ground),
          `${name} on a ${id} note`
        ).toBeGreaterThanOrEqual(4.5);
      }
    }
  });

  it('keeps them readable on the plain hex page an older WebKit paints instead', () => {
    const pages = [...PICKER.matchAll(/light: '(#[0-9a-f]{6})', dark: '(#[0-9a-f]{6})'/g)].map(
      (m) => hex(m[isDark ? 2 : 1])
    );
    expect(pages).toHaveLength(14);
    for (const ground of pages) {
      for (const name of ['--text-secondary', '--text-tertiary', '--text-muted', '--error']) {
        expect(
          contrast(over(tokens[name], ground, tokens), ground),
          `${name} on a fallback page`
        ).toBeGreaterThanOrEqual(4.5);
      }
    }
  });

  it("keeps a note tag readable on the open note's row of an Index card, the darkest ground it has", () => {
    const tag = /\n\.note-tag \{[^}]*color: var\((--text-[a-z]+)\)/.exec(CSS)?.[1] ?? '';
    const card = isDark
      ? hex(tokens['--bg-elevated'])
      : (hex(tokens['--bg-base']).map((c, i) =>
          Math.round(c * 0.4 + hex(tokens['--bg-sidebar'])[i] * 0.6)
        ) as Rgb);
    const row = over(tokens['--hover-overlay'], card, tokens);
    expect(
      contrast(over(tokens[tag], row, tokens), row),
      `${tag} on the row`
    ).toBeGreaterThanOrEqual(4.5);
  });

  it('gives the small Sort and New buttons on a section band real margin over 4.5, pinned or not', () => {
    const action =
      /\n\.section-actions button \{[^}]*color: var\((--text-[a-z]+)\)/.exec(CSS)?.[1] ?? '';
    const band = hex(tokens['--bg-inset']);
    const pinned = over(tokens['--hover-overlay'], band, tokens);
    for (const [where, ground] of [
      ['the band', band],
      ['the pinned band', pinned],
    ] as const) {
      expect(
        contrast(over(tokens[action], ground, tokens), ground),
        `${action} on ${where}`
      ).toBeGreaterThanOrEqual(4.7);
    }
  });

  it('keeps the check marks of an empty state readable on the Agenda card, its darkest ground', () => {
    const mark = /\n\.empty-state-check \{[^}]*color: var\((--[a-z-]+)\)/.exec(CSS)?.[1] ?? '';
    const card = hex(tokens['--bg-inset']);
    expect(contrast(hex(tokens[mark]), card), `${mark} on the card`).toBeGreaterThanOrEqual(4.7);
  });

  it('keeps the steps in order, with faint below them for decoration only', () => {
    const [secondary, tertiary, muted, faint] = [
      '--text-secondary',
      '--text-tertiary',
      '--text-muted',
      '--text-faint',
    ].map((name) => alphaOf(tokens[name]));
    expect(secondary).toBeGreaterThan(tertiary);
    expect(tertiary).toBeGreaterThan(muted);
    expect(muted).toBeGreaterThan(faint);
  });

  it('draws control edges at 3:1 or better', () => {
    const value = isDark ? controlBorder.dark : controlBorder.light;
    for (const surface of SURFACES) {
      const ground = hex(tokens[surface]);
      expect(
        contrast(over(value, ground, tokens), ground),
        `--border-control on ${surface}`
      ).toBeGreaterThanOrEqual(3);
    }
  });

  it('keeps error, warning and success readable on the paper, the page and their own fill', () => {
    for (const name of ['--error', '--status-error', '--warning', '--success']) {
      for (const surface of ['--bg-editor', '--bg-base']) {
        expect(on(name, surface), `${name} on ${surface}`).toBeGreaterThanOrEqual(4.5);
      }
    }
    for (const name of ['error', 'warning', 'success']) {
      expect(
        contrast(hex(tokens[`--${name}`]), hex(tokens[`--${name}-muted`])),
        `--${name} on its fill`
      ).toBeGreaterThanOrEqual(4.5);
      expect(
        contrast(hex(tokens['--text-primary']), hex(tokens[`--${name}-muted`])),
        `toast text on --${name}-muted`
      ).toBeGreaterThanOrEqual(7);
    }
  });
});
