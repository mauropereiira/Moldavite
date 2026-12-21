import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import process from 'node:process';
import { describe, expect, it } from 'vitest';

// jsdom does no layout. These pin by their text the rules that bring each
// control found under 44pt up to a full target; the sizes themselves were
// measured in WebKit and with taps on the simulator.
const mobile = readFileSync(join(process.cwd(), 'src/mobile.css'), 'utf8');
const targets = mobile.slice(mobile.indexOf('/* TOUCH TARGETS'), mobile.indexOf('/* READING'));
const MOBILE = "html[data-platform='mobile']";

function rule(selector: string): string {
  const flat = targets.replace(/\s+/g, ' ');
  const start = flat.indexOf(`${selector} {`);
  expect(start, selector).toBeGreaterThan(-1);
  return flat.slice(start, flat.indexOf('}', start));
}

describe('controls that were under 44pt on iPhone and iPad', () => {
  it('reaches Linked mentions into the footer only while folded and above one', () => {
    const reach = rule(
      `${MOBILE} .backlinks-panel:has(+ .editor-footer) > button[aria-expanded='false']::after`
    );
    expect(reach).toContain('top: 100%');
    expect(reach).toContain('height: calc(var(--touch-target) - 32px)');
    // The footer's own controls stay on top of that reach.
    expect(rule(`${MOBILE} .editor-footer-right`)).toContain('position: relative');
    expect(
      rule(
        `${MOBILE} .backlinks-panel > button[aria-expanded='true'], ${MOBILE} .backlinks-panel:not(:has(+ .editor-footer)) > button`
      )
    ).toContain('min-height: var(--touch-target)');
  });

  it('gives the note title a full field out of the header padding', () => {
    const title = rule(`${MOBILE} .note-header h1 :is(input, textarea)`);
    expect(title).toContain('min-height: var(--touch-target)');
    expect(title).toContain('margin: -7px 0 !important');
    expect(title).toContain('padding: 7px 0 !important');
  });

  it('sizes the Settings controls', () => {
    const info = rule(`${MOBILE} .settings-info`);
    expect(info).toContain('min-width: var(--touch-target)');
    expect(info).toContain('min-height: var(--touch-target)');
    expect(
      rule(
        `${MOBILE} :is(.settings-btn, .settings-search, .settings-input, .tag-filter-input, .empty-state-action)`
      )
    ).toContain('min-height: var(--touch-target)');
    expect(rule(`${MOBILE} .settings-dialog select.settings-input`)).toContain(
      'padding-block: 11px'
    );
  });

  it('stops Sort and New, and the month arrows, overlapping their neighbours', () => {
    expect(rule(`${MOBILE} .index-overlay-content .section-header button`)).toContain(
      'margin-inline: -4px'
    );
    expect(rule(`${MOBILE} .calendar-nav-button`)).toContain('margin-inline: 0');
  });

  it('sizes the text links, the Timeline help and the Open tabs chevron', () => {
    expect(rule(`${MOBILE} .pad-hover-inline`)).toContain('min-height: var(--touch-target)');
    const help = rule(`${MOBILE} .timeline-view-header .pad-hover`);
    expect(help).toContain('min-width: var(--touch-target)');
    expect(help).toContain('min-height: var(--touch-target)');
    expect(rule(`${MOBILE} .tab-overflow`)).toContain('min-width: var(--touch-target)');
  });

  it('wraps a long Graph error under the title instead of pushing Close off the screen', () => {
    const words = rule(`${MOBILE} .graph-view-header > div:first-child`);
    expect(words).toContain('min-width: 0');
    expect(words).toContain('flex-wrap: wrap');
    expect(rule(`${MOBILE} .graph-view-header > div:first-child > span`)).toContain(
      'white-space: normal !important'
    );
    expect(rule(`${MOBILE} .graph-view-header > div:last-child`)).toContain('flex: none');
  });

  it('makes the month row as tall as its arrows, which the calendar clipped by 3pt', () => {
    expect(rule(`${MOBILE} :has(> .calendar-nav-button)`)).toContain(
      'min-height: var(--touch-target)'
    );
  });

  it('lets the Search field shrink in a 320pt window instead of running off it', () => {
    expect(rule(`${MOBILE} .quick-switcher-input`)).toContain('min-width: 0');
  });
});
