import { describe, expect, it } from 'vitest';
import { renameTagInContent } from './tags';
import { markdownToHtml } from './fileSystem';

describe('renameTagInContent', () => {
  it('renames visible tag text without changing links, code, preformatted text, or URL fragments', () => {
    const content = [
      '<p>Use #old here.</p>',
      '<p><a href="https://example.com/#old">linked #old</a></p>',
      '<p><code>#old</code> and <span>#OLD</span></p>',
      '<pre><code>#old in a sample</code></pre>',
      '<p>Reference https://example.com/page#old but rename #old.</p>',
    ].join('');

    expect(renameTagInContent(content, 'old', 'new')).toBe(
      [
        '<p>Use #new here.</p>',
        '<p><a href="https://example.com/#old">linked #old</a></p>',
        '<p><code>#old</code> and <span>#new</span></p>',
        '<pre><code>#old in a sample</code></pre>',
        '<p>Reference https://example.com/page#old but rename #new.</p>',
      ].join('')
    );
  });

  it('preserves Markdown links, images, code spans, and code blocks', () => {
    const content = [
      'Visible #old',
      '`inline #old` and ``another #old``',
      '[linked #old](https://example.com/page#old)',
      '![alt #old](https://example.com/image.png#old)',
      'https://example.com/plain#old and #OLD',
      '```md',
      '#old in a fence',
      '```',
      '    #old in indented code',
    ].join('\n');

    expect(renameTagInContent(content, 'old', 'new')).toBe(
      [
        'Visible #new',
        '`inline #old` and ``another #old``',
        '[linked #old](https://example.com/page#old)',
        '![alt #old](https://example.com/image.png#old)',
        'https://example.com/plain#old and #new',
        '```md',
        '#old in a fence',
        '```',
        '    #old in indented code',
      ].join('\n')
    );
  });

  it('still renames visible text around a literal less-than sign', () => {
    expect(renameTagInContent('2 < 3 and #old', 'old', 'new')).toBe('2 < 3 and #new');
  });
});

describe('renameTagInContent on Markdown with code and wiki links', () => {
  it('leaves HTML inside a fenced code block alone', () => {
    const content = 'Text #old\n\n```html\n<div>#old</div>\n<p>#old</p>\n```\n\nAfter #old';
    expect(renameTagInContent(content, 'old', 'new')).toBe(
      'Text #new\n\n```html\n<div>#old</div>\n<p>#old</p>\n```\n\nAfter #new'
    );
  });

  it('leaves HTML inside inline code alone', () => {
    expect(renameTagInContent('Use `<b>#old</b>` and #old', 'old', 'new')).toBe(
      'Use `<b>#old</b>` and #new'
    );
  });

  it('leaves the heading part of a wiki link target alone', () => {
    const content = 'See [[Guide#old]], [[Label|Guide#old]] and ![[Guide#old]] for #old';
    const renamed = renameTagInContent(content, 'old', 'new');
    expect(renamed).toBe('See [[Guide#old]], [[Label|Guide#old]] and ![[Guide#old]] for #new');

    const wikiLinks = (markdown: string) => {
      const reopened = document.createElement('div');
      reopened.innerHTML = markdownToHtml(markdown);
      return [...reopened.querySelectorAll('wiki-link')].map((link) => ({
        target: link.getAttribute('data-target'),
        label: link.getAttribute('data-label'),
      }));
    };
    expect(wikiLinks(renamed)).toEqual(wikiLinks(content));
    expect(wikiLinks(renamed)).toHaveLength(3);
  });

  it('still renames tags beside raw HTML outside code', () => {
    expect(renameTagInContent('<div>#old</div>\n\n#old', 'old', 'new')).toBe(
      '<div>#new</div>\n\n#new'
    );
  });
});
