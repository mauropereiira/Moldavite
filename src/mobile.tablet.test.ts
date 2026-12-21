import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import process from 'node:process';
import { describe, expect, it } from 'vitest';

// jsdom does no layout, so these pin by their text the rules that split the
// phone layout from the iPad's and the fixes from the 2.12 device audit.
const css = readFileSync(join(process.cwd(), 'src/mobile.css'), 'utf8');
const PHONE = '@media (max-width: 699px), (max-height: 499px) {';
const TABLET = '@media (min-width: 700px) and (min-height: 500px) {';

function blocks(opener: string): string {
  const found: string[] = [];
  let at = css.indexOf(opener);
  while (at > -1) {
    let depth = 0;
    let end = at;
    for (let i = at; i < css.length; i++) {
      if (css[i] === '{') depth++;
      if (css[i] === '}' && --depth === 0) {
        end = i;
        break;
      }
    }
    found.push(css.slice(at, end));
    at = css.indexOf(opener, end);
  }
  return found.join('\n');
}

const phone = blocks(PHONE);
const tablet = blocks(TABLET);

describe('phone-only layout', () => {
  it.each([
    ['the full-screen Search page', '.quick-switcher-container {'],
    ['the one-column Agenda', '.app-agenda-grid {'],
    ['the unbounded note measure', '.note-view-only {'],
    ['the full-screen onboarding sheet', '.app-onboarding-scrim .modal-elevated {'],
  ])('keeps %s off an iPad-sized window', (_name, selector) => {
    expect(phone).toContain(`html[data-platform='mobile'] ${selector}`);
    const occurrences = css.split(`html[data-platform='mobile'] ${selector}`).length - 1;
    const inPhone = phone.split(`html[data-platform='mobile'] ${selector}`).length - 1;
    const inTablet = tablet.split(`html[data-platform='mobile'] ${selector}`).length - 1;
    expect(occurrences - inPhone - inTablet).toBe(0);
  });

  it('scrolls the Index as one page instead of two-row cards', () => {
    expect(phone).toContain('.app-index-grid[data-stacked] {\n    height: auto;');
    expect(phone).toContain('max-height: calc(var(--app-height) * 0.62);');
  });
});

describe('fixes that apply to every iOS window', () => {
  it('stretches a folded Index card across the column', () => {
    expect(css).toMatch(
      /\.app-index-grid\[data-stacked\]\s+> \.index-card:has\(> \.index-section\[data-collapsed\]\) \{\s+align-self: stretch;/
    );
  });

  it('ends the Search page at the keyboard', () => {
    expect(css).toContain(':is(.modal-backdrop-dark, .settings-scrim, .quick-switcher-backdrop) {');
  });

  it('gives every button a full touch target, not only those in dialogs', () => {
    expect(css).toContain(
      "html[data-platform='mobile'] .btn {\n  min-height: var(--touch-target);"
    );
    expect(css).toContain(
      "html[data-platform='mobile'] :is(.tab-close, .tab-pin, .tab-pin-mark) {\n  width: var(--touch-target);"
    );
  });

  it('keeps tooltips for a trackpad and hides them for a finger', () => {
    expect(css).toContain(
      "@media (hover: none), (pointer: coarse) {\n  html[data-platform='mobile'] [data-tooltip]::after {\n    display: none;"
    );
  });

  it('never sets chrome text below 11px', () => {
    const small = [...css.matchAll(/font-size: (\d+)px/g)].map((m) => Number(m[1]));
    expect(Math.min(...small)).toBeGreaterThanOrEqual(11);
  });
});

describe('text field focus ring', () => {
  const start = css.indexOf('textarea):focus-visible {');
  const ruleStart = css.lastIndexOf('}', start);
  const selector = css.slice(ruleStart + 1, start + 'textarea):focus-visible'.length);

  it('is dropped only while the software keyboard is up, where the caret already marks the field', () => {
    expect(start).toBeGreaterThan(-1);
    expect(selector).toContain("html[data-platform='mobile'][data-keyboard='open']");
    expect(css.slice(start, css.indexOf('}', start))).toContain('outline: none');
  });

  it('stays for an iPad with a hardware keyboard and no trackpad, which still reports hover: none', () => {
    const before = css.slice(0, start);
    const opened = before.lastIndexOf('@media');
    const enclosing = before.slice(opened);
    const depth = enclosing.split('{').length - enclosing.split('}').length;
    expect(
      opened > -1 && depth > 0 ? enclosing.slice(0, enclosing.indexOf('{')) : ''
    ).not.toContain('hover');
  });
});
