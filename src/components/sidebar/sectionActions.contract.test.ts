import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import process from 'node:process';
import { describe, expect, it } from 'vitest';

const read = (path: string) => readFileSync(join(process.cwd(), path), 'utf8');
const CSS = read('src/index.css');

// An inline colour beats the stylesheet, so a band button that sets its own
// keeps the old, fainter colour whatever `.section-actions button` says.
describe('section band actions', () => {
  it.each(['SidebarNotesList', 'SidebarFolderTree', 'SidebarDailyList', 'TagsSection'])(
    '%s leaves the colour of its band buttons to the stylesheet',
    (name) => {
      const source = read(`src/components/sidebar/${name}.tsx`);
      const action = /rightAction=\{[\s\S]*?\n\s+\}\n\s+>/.exec(source)?.[0] ?? '';
      expect(action).toContain('<button');
      expect(action).not.toContain('style');
    }
  );

  it('brightens a band button on hover from the stylesheet', () => {
    expect(CSS).toMatch(/\.section-actions button:hover \{\s*color: var\(--text-primary\);/);
  });
});
