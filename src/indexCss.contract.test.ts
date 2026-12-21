/** jsdom applies no CSS, so these tests read index.css and check the rules that carry a design or accessibility promise. */

import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import process from 'node:process';
import { describe, expect, it } from 'vitest';

const CSS = readFileSync(join(process.cwd(), 'src/index.css'), 'utf8')
  .replace(/\/\*[\s\S]*?\*\//g, '')
  .replace(/\s+/g, ' ');

/** The declarations of every rule whose selector list is exactly `selector`. */
function rules(selector: string): string[] {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&').replace(/ /g, '\\s*');
  return [...CSS.matchAll(new RegExp(`(?:^|[{}])\\s*${escaped}\\s*\\{([^}]*)\\}`, 'g'))].map(
    (m) => m[1]
  );
}

function rule(selector: string): string {
  const found = rules(selector);
  expect(found, selector).toHaveLength(1);
  return found[0];
}

describe('index.css', () => {
  it('keeps list rows visible when reduced motion cancels their entrance animation', () => {
    expect(CSS).toMatch(
      /prefers-reduced-motion: reduce\) \{ \*, \*::before, \*::after \{ animation: none !important;/
    );
    for (const selector of ['.list-item-stagger', '.event-item-enter']) {
      const declarations = rule(selector);
      expect(declarations, selector).toMatch(/animation: [^;]* both;/);
      expect(declarations, selector).not.toMatch(/(^|;)\s*opacity: 0;/);
    }
  });

  it('defines the shell height on every platform, so desktop needs no fallback for it', () => {
    expect(CSS).toMatch(/:root \{[^}]*--app-height: 100vh;/);
  });

  it("squares Tailwind's bare rounded utility, which ignores the radius tokens", () => {
    expect(rule('.rounded')).toContain('border-radius: 0');
  });

  it('sizes note headings and code from the note font size', () => {
    for (const heading of ['.tiptap h1', '.tiptap h2', '.tiptap h3']) {
      expect(rule(heading)).toMatch(/font-size: [\d.]+em;/);
    }
    expect(rule('.tiptap h4, .tiptap h5, .tiptap h6')).toContain('font-size: max(16px, 1em)');
    expect(rule('.tiptap pre code')).toContain('font-size: 0.875em');
    expect(rule('.tiptap pre.raw-markdown')).toContain('font-size: 0.875em');
  });

  it('never lets a generic input rule outrank a class', () => {
    expect(CSS).not.toMatch(/[{}]\s*input\[type='text'\][^{]*\{/);
    expect(CSS).toMatch(/:where\( ?input\[type='text'\], input\[type='search'\]/);
    expect(rule('.quick-switcher-input')).toContain('border: none');
  });

  it('draws a 2px focus ring and never removes it from menu rows or task boxes', () => {
    expect(rule(':focus-visible')).toContain('outline: 2px solid var(--focus-ring)');
    expect(rule('.focus-ring:focus-visible')).toContain('outline: 2px solid var(--focus-ring)');
    expect(rule(':is(.tabs-menu-open, .tabs-menu-icon):focus-visible')).not.toContain(
      'outline: none'
    );
    expect(rule(".tiptap input[type='checkbox']:focus-visible")).toContain('outline: 2px solid');
    expect(CSS).not.toMatch(/flex-shrink: 0 !important; outline: none !important/);
  });

  it('shows the palette pin button when the keyboard reaches it', () => {
    expect(CSS).toMatch(/\.quick-switcher-pin:focus-visible,[^{]*\{ opacity: 1; \}/);
  });

  it('draws task boxes, switches and inputs with the control border', () => {
    expect(CSS).toContain('border: 1.5px solid var(--border-control) !important');
    expect(rule('.settings-toggle')).toContain('border: 1px solid var(--border-control)');
    expect(rule('.input')).toContain('border: 1px solid var(--border-control)');
  });

  it('marks a finished task with colour and a strike, not half opacity', () => {
    const finished = CSS.match(/\.tiptap li\[data-checked='true'\] > div span \{([^}]*)\}/)?.[1];
    expect(finished).toContain('color: var(--text-secondary) !important');
    expect(finished).not.toContain('opacity');
  });

  it('keeps destructive buttons red and an on switch tinted under the pointer', () => {
    expect(CSS).toMatch(
      /:is\(\.btn-danger, \.btn-danger-gradient, \.settings-btn-danger, \.toolbar-button-danger\):not\( :disabled \):not\(\[aria-disabled='true'\]\):hover \{ color: var\(--error\) !important;/
    );
    expect(CSS).toMatch(
      /button\.settings-toggle\[aria-checked='true'\][^{]*:hover \{ background-color: color-mix\(in srgb, var\(--accent-primary\) 26%, transparent\) !important;/
    );
  });

  it('gives the primary button more weight than a plain one', () => {
    expect(rule('.btn-primary')).toContain('border-color: var(--text-primary)');
    expect(rule('.btn-primary')).toContain('font-weight: 600');
  });

  it('tells native controls which scheme each mode is and themes select popups', () => {
    expect(CSS).toMatch(/--bg-card: color-mix[^}]*color-scheme: light;/);
    expect(CSS).toMatch(/--bg-card: var\(--bg-elevated\);[^}]*color-scheme: dark;/);
    expect(rule('select :is(option, optgroup)')).toContain('background-color: var(--bg-elevated)');
  });

  it('measures the view-only line in the note body font, so it lines up with the text', () => {
    expect(rule('.note-view-only')).toContain('font-size: var(--editor-font-size)');
    expect(rule('.note-view-only')).toContain('font-family: var(--editor-font-family)');
    expect(rule('.note-view-only > *')).toContain('font-size: 10px');
  });

  it('rings a focused Settings dropdown: it has no caret to show where the focus is', () => {
    expect(rule('.settings-dialog select:focus-visible')).toContain(
      'outline: 2px solid var(--focus-ring)'
    );
  });

  it('draws native radios and checkboxes in the theme accent, not the system blue', () => {
    expect(CSS).toMatch(/color-scheme: light; accent-color: var\(--accent-primary\);/);
  });

  it('answers forced colours and a request for more contrast', () => {
    expect(CSS).toContain('@media (forced-colors: active)');
    expect(CSS).toContain('@media (prefers-contrast: more)');
  });

  it('has one scrollbar definition with a thumb that can be seen', () => {
    expect(rules('::-webkit-scrollbar')).toHaveLength(1);
    expect(rule('::-webkit-scrollbar-thumb')).toContain('background: var(--scrollbar-thumb)');
  });

  it('labels the note colour control in US spelling and keeps small labels at 10px or more', () => {
    expect(CSS).not.toContain("'Colour'");
    expect(CSS).not.toMatch(/font-size: 9px/);
  });

  it('paints a coloured note from plain hex, and mixes it into the theme only where color-mix exists', () => {
    expect(rule('.note-tinted')).toMatch(/background-color: var\(--note-fallback-light\)/);
    expect(rule('.dark .note-tinted')).toMatch(/background-color: var\(--note-fallback-dark\)/);
    expect(rule('.note-tinted')).not.toContain('color-mix');

    const supported =
      /@supports \(color: color-mix\(in srgb, red, blue\)\) \{ ([^{}]*) \{([^{}]*)\} \}/.exec(CSS);
    expect(supported?.[1]).toBe('.note-tinted, .dark .note-tinted');
    expect(supported?.[2]).toMatch(
      /background-color: color-mix\(in srgb, var\(--note-tint\) 14%, var\(--bg-editor\)\)/
    );
  });

  it('shows a link underline at rest strongly enough to be seen', () => {
    expect(rule('.tiptap a::after, .tiptap wiki-link::after')).toContain('opacity: 0.7');
  });
});
