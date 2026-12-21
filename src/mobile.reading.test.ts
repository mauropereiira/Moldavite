import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import process from 'node:process';
import { describe, expect, it } from 'vitest';

// jsdom does no layout, so these pin by their text the rules behind the
// reading settings: line spacing, the full-screen note and Compact mode.
const read = (file: string) => readFileSync(join(process.cwd(), file), 'utf8');
const base = read('src/index.css');
const mobile = read('src/mobile.css');
const COMPACT = "html[data-platform='mobile'].compact-mode";

function rule(source: string, selector: string): string {
  const start = source.indexOf(`${selector} {`);
  expect(start, selector).toBeGreaterThan(-1);
  return source.slice(start, source.indexOf('}', start));
}

describe('line spacing', () => {
  it('scales the gaps between paragraphs, lists, quotes and round headings', () => {
    for (const selector of [
      '.tiptap p',
      '.tiptap h1',
      '.tiptap h2',
      '.tiptap li',
      '.tiptap blockquote',
    ]) {
      expect(rule(base, selector), selector).toContain('var(--editor-block-gap)');
    }
  });

  it('gives task rows their own line height, which follows the setting', () => {
    expect(rule(base, ".tiptap ul[data-type='taskList'] li[data-type='taskItem'] > div")).toContain(
      'line-height: var(--editor-task-line-height)'
    );
  });

  it('leaves spacing as it was until a step is chosen', () => {
    const root = rule(base, ':root');
    expect(root).toContain('--editor-block-gap: 1;');
    expect(root).toContain('--editor-task-line-height: 1.5;');
  });
});

describe('the full-screen note button', () => {
  it('is a full touch target in the corner the rail left', () => {
    const button = rule(mobile, "html[data-platform='mobile'] .note-fullscreen-toggle");
    expect(button).toContain('width: var(--touch-target)');
    expect(button).toContain('height: var(--touch-target)');
  });

  it('gets room in the top bar, and room above the note when there is no bar', () => {
    expect(mobile).toContain(":has(> .note-fullscreen-toggle[data-side='left'])\n  > .tab-bar {");
    expect(mobile).toContain('.editor-root:not(:has(> .tab-bar)) .editor-paper {');
  });
});

describe('Compact mode on iPhone and iPad', () => {
  const compact = mobile.slice(mobile.indexOf('/* COMPACT MODE')).replace(/\/\*[\s\S]*?\*\//g, '');
  const give = 'min(8px, max(calc(var(--safe-bottom) - 14px), 0px))';

  it('draws the footer slimmer by no more than its own bottom padding', () => {
    expect(rule(mobile, COMPACT)).toContain(`--compact-bottom-give: ${give}`);
    // The padding the controls hang into; the two must stay the same length.
    expect(rule(mobile, "html[data-platform='mobile'] .editor-footer")).toContain(
      'max(calc(var(--safe-bottom) - 14px), 0px)'
    );
    expect(rule(mobile, `${COMPACT} .editor-footer`)).toContain(
      'min-height: calc(var(--touch-target) - var(--compact-bottom-give))'
    );
    expect(rule(mobile, `${COMPACT} .editor-footer-right`)).toContain(
      'margin-bottom: calc(-1 * var(--compact-bottom-give))'
    );
  });

  it('leaves every control its 44pt box, with no reach over a neighbour or the note', () => {
    // An invisible ::after 4pt past each edge took taps from the row above
    // and covered the last line of the note.
    expect(compact).not.toMatch(/::(before|after)/);
    expect(compact).not.toMatch(/inset:\s*-/);
    const heights = [...compact.matchAll(/([^{}]+)\{[^}]*?\b(?:min-)?height:\s*([^;]+);/g)];
    expect(heights.map(([, selector, value]) => [selector.trim(), value])).toEqual([
      [`${COMPACT} .note-header h1 :is(input, textarea)`, 'var(--touch-target)'],
      [`${COMPACT} .editor-footer`, 'calc(var(--touch-target) - var(--compact-bottom-give))'],
    ]);
    expect(compact).not.toMatch(
      /\.(tab|mobile-formatting|toolbar-button|sidebar-item|note-card)\b/
    );
  });

  it('takes the air off the title block and the margins', () => {
    expect(rule(mobile, COMPACT)).toContain('--mobile-page-inset: 12px');
    expect(rule(mobile, `${COMPACT} .note-header`)).toContain('padding: 8px 0 !important');
    expect(rule(mobile, `${COMPACT} .tiptap`)).toContain('padding-top: 10px');
  });
});
