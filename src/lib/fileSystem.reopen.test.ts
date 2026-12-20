/** Edit, save and reopen: the node types and attributes must come back, not only the text. */

import { afterEach, describe, expect, it } from 'vitest';
import { Editor } from '@tiptap/core';
import type { Node as ProseMirrorNode } from '@tiptap/pm/model';
import { createNoteExtensions } from '@/components/editor/noteExtensions';
import { htmlToMarkdown, noteContentToEditorHtml } from './fileSystem';

let editor: Editor;
afterEach(() => editor?.destroy());

function open(markdown: string): Editor {
  editor?.destroy();
  editor = new Editor({
    extensions: createNoteExtensions(),
    content: noteContentToEditorHtml(markdown),
  });
  return editor;
}

function save(): string {
  return htmlToMarkdown(editor.getHTML());
}

/** Type one character at the end of the last textblock, as a user finishing a line would. */
function appendToLastBlock(text: string): void {
  let end = -1;
  editor.state.doc.descendants((node, pos) => {
    if (node.isTextblock) end = pos + node.nodeSize - 1;
  });
  editor.view.dispatch(editor.state.tr.insertText(text, end));
}

function nodes(type: string): ProseMirrorNode[] {
  const found: ProseMirrorNode[] = [];
  editor.state.doc.descendants((node) => {
    if (node.type.name === type) found.push(node);
  });
  return found;
}

function marks(type: string): Record<string, unknown>[] {
  const found: Record<string, unknown>[] = [];
  editor.state.doc.descendants((node) => {
    for (const mark of node.marks) if (mark.type.name === type) found.push(mark.attrs);
  });
  return found;
}

describe('a code block with a backtick fence indented inside it', () => {
  it('keeps every line in the block after an edit', () => {
    open('Intro');
    editor.commands.setContent(
      '<pre><code class="language-js">before\n  ```\n# inside code\nafter</code></pre><p>tail</p>'
    );
    appendToLastBlock('!');
    open(save());

    const [block] = nodes('codeBlock');
    expect(nodes('codeBlock')).toHaveLength(1);
    expect(block.textContent.replace(/\n$/, '')).toBe('before\n  ```\n# inside code\nafter');
    expect(block.attrs.language).toBe('js');
    expect(nodes('heading')).toHaveLength(0);
  });
});

describe('an aligned block', () => {
  it('keeps the wiki links of a centered paragraph that is the whole note', () => {
    open('See [[Alias|Other]] and [[Plain]] today');
    editor.commands.setTextAlign('center');
    open(save());

    const links = nodes('wikiLink');
    expect(links.map((link) => link.attrs['data-label'])).toEqual(['Alias', 'Plain']);
    expect(links[0].attrs['data-raw-target']).toBe('Other');
    expect(nodes('paragraph')[0].attrs.textAlign).toBe('center');

    appendToLastBlock('!');
    open(save());
    expect(nodes('wikiLink')).toHaveLength(2);
  });

  it('keeps literal brackets in a legacy HTML body', () => {
    open('<p style="text-align: center">[[x]]</p><ul><li><p>item</p></li></ul>');
    expect(nodes('wikiLink')).toHaveLength(0);
    expect(nodes('bulletList')).toHaveLength(1);
  });

  it.each([1, 2, 6])('keeps a centered level-%i heading centered', (level) => {
    open(`${'#'.repeat(level)} Title\n\nBody`);
    editor.commands.setTextSelection(2);
    editor.commands.setTextAlign('center');
    appendToLastBlock('!');
    open(save());

    const [heading] = nodes('heading');
    expect(heading.attrs).toMatchObject({ level, textAlign: 'center' });
    expect(heading.textContent).toBe('Title');
    expect(nodes('paragraph')[0].textContent).toBe('Body!');
  });

  it('keeps an aligned heading with wiki links as the whole note', () => {
    open('## See [[Other]]');
    editor.commands.setTextAlign('right');
    open(save());
    expect(nodes('heading')[0].attrs).toMatchObject({ level: 2, textAlign: 'right' });
    expect(nodes('wikiLink')).toHaveLength(1);
  });
});

describe('images when another paragraph is edited', () => {
  it('keeps the link around a linked image', () => {
    open('[![Logo](images/a.png)](https://example.org)\n\nLast paragraph');
    appendToLastBlock('!');
    const saved = save();
    open(saved);

    expect(saved).toContain('[![Logo](images/a.png)](https://example.org)');
    expect(nodes('paragraph').slice(-1)[0]?.textContent).toBe('Last paragraph!');
  });

  it('keeps a linked image and a wiki link beside it as written', () => {
    open('[![L](images/a.png)](https://x.org) and [[Note]]\n\nLast paragraph');
    appendToLastBlock('!');
    expect(save()).toBe('[![L](images/a.png)](https://x.org) and [[Note]]\n\nLast paragraph!');
  });

  it('keeps the title of an inline image and its sentence in one block', () => {
    open('Before ![Alt](images/a.png "A title") after\n\nLast paragraph');
    appendToLastBlock('!');
    const saved = save();
    open(saved);

    expect(saved).toContain('Before ![Alt](images/a.png "A title") after');
    expect(saved.split('\n\n')).toHaveLength(2);
  });

  it('keeps a standalone image resizable and its title', () => {
    open('![Alt](images/a.png "A title")\n\nLast paragraph');
    const [image] = nodes('image');
    expect(image.attrs).toMatchObject({ alt: 'Alt', title: 'A title' });
    editor.commands.setNodeSelection(0);
    editor.commands.updateAttributes('image', { width: '120' });
    appendToLastBlock('!');
    open(save());

    expect(nodes('image')[0].attrs).toMatchObject({ alt: 'Alt', title: 'A title', width: 120 });
    expect(marks('link')).toHaveLength(0);
  });
});
