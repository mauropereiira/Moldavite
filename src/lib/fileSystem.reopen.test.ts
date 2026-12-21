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

/** The same, as unmarked text: typing on after a link would extend it, as with text links. */
function appendPlainToLastBlock(text: string): void {
  let end = -1;
  editor.state.doc.descendants((node, pos) => {
    if (node.isTextblock) end = pos + node.nodeSize - 1;
  });
  editor.view.dispatch(editor.state.tr.insert(end, editor.schema.text(text)));
}

/** Typing at `pos`: the editor's text-input handlers first, then ProseMirror's own insert. */
function typeAt(pos: number, text: string): void {
  const { view } = editor;
  const insert = () => view.state.tr.insertText(text, pos);
  const handled = view.someProp('handleTextInput', (handle) =>
    handle(view, pos, pos, text, insert)
  );
  if (!handled) view.dispatch(insert());
}

function endOfLastBlock(): number {
  let end = -1;
  editor.state.doc.descendants((node, pos) => {
    if (node.isTextblock) end = pos + node.nodeSize - 1;
  });
  return end;
}

function afterFirstInlineImage(): number {
  let after = -1;
  editor.state.doc.descendants((node, pos) => {
    if (after < 0 && node.type.name === 'inlineImage') after = pos + node.nodeSize;
  });
  return after;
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

function inlineImages(): { attrs: Record<string, unknown>; href: string | null }[] {
  const found: { attrs: Record<string, unknown>; href: string | null }[] = [];
  editor.state.doc.descendants((node) => {
    if (node.type.name !== 'inlineImage') return;
    const link = node.marks.find((mark) => mark.type.name === 'link');
    found.push({ attrs: node.attrs, href: link ? String(link.attrs.href) : null });
  });
  return found;
}

describe('images inside a paragraph', () => {
  const badge = '[![CI](https://img.example/ci.svg)](https://ci.example/run)';

  it('shows a linked badge as a picture carrying the link', () => {
    open(`${badge}\n\nLast paragraph`);
    expect(inlineImages()).toEqual([
      {
        attrs: expect.objectContaining({ src: 'https://img.example/ci.svg', alt: 'CI' }),
        href: 'https://ci.example/run',
      },
    ]);
    expect(nodes('image')).toHaveLength(0);

    appendToLastBlock('!');
    expect(save()).toBe(`${badge}\n\nLast paragraph!`);
    open(save());
    expect(inlineImages()[0].href).toBe('https://ci.example/run');
  });

  it('keeps a linked badge when its own paragraph is edited', () => {
    open(badge);
    appendPlainToLastBlock(' passing');
    expect(save()).toBe(`${badge} passing`);
    open(save());
    expect(inlineImages()).toHaveLength(1);
    expect(nodes('paragraph')).toHaveLength(1);
  });

  it('keeps several badges in a row', () => {
    const row =
      '[![A](https://img.example/a.svg)](https://a.example) [![B](https://img.example/b.svg)](https://b.example)';
    open(row);
    expect(inlineImages().map((image) => [image.attrs.alt, image.href])).toEqual([
      ['A', 'https://a.example'],
      ['B', 'https://b.example'],
    ]);
    appendPlainToLastBlock(' and more');
    expect(save()).toBe(`${row} and more`);
    open(save());
    expect(inlineImages()).toHaveLength(2);
  });

  it('keeps an image mid-sentence in one paragraph', () => {
    open('Before ![Alt](images/a.png) after');
    expect(nodes('paragraph')).toHaveLength(1);
    expect(inlineImages()).toEqual([
      { attrs: expect.objectContaining({ src: 'images/a.png', alt: 'Alt' }), href: null },
    ]);
    appendToLastBlock('wards');
    expect(save()).toBe('Before ![Alt](images/a.png) afterwards');
    open(save());
    expect(nodes('paragraph')).toHaveLength(1);
    expect(inlineImages()).toHaveLength(1);
  });

  it('keeps the title of an inline image', () => {
    open('See ![Alt](images/a.png "A title") here');
    expect(inlineImages()[0].attrs).toMatchObject({ alt: 'Alt', title: 'A title' });
    appendToLastBlock('!');
    expect(save()).toBe('See ![Alt](images/a.png "A title") here!');
  });

  it('keeps a linked image with a title', () => {
    open('[![Alt](images/a.png "T")](https://x.example) text');
    expect(inlineImages()).toEqual([
      {
        attrs: expect.objectContaining({ src: 'images/a.png', alt: 'Alt', title: 'T' }),
        href: 'https://x.example',
      },
    ]);
    appendToLastBlock('!');
    expect(save()).toBe('[![Alt](images/a.png "T")](https://x.example) text!');
  });

  it('writes an inline image the editor made new as Markdown', () => {
    open('Start');
    editor.commands.insertContentAt(editor.state.doc.content.size - 1, [
      { type: 'text', text: ' ' },
      {
        type: 'inlineImage',
        attrs: { src: 'images/new one.png', alt: 'a [b]', title: 'say "hi"' },
      },
    ]);
    expect(save()).toBe('Start ![a \\[b\\]](<images/new one.png> "say \\"hi\\"")');
    open(save());
    expect(inlineImages()[0].attrs).toMatchObject({
      src: 'images/new%20one.png',
      title: 'say "hi"',
    });
  });
});

describe('a standalone image', () => {
  it('stays a resizable block image and saves as before', () => {
    open('![Alt](images/a.png "A title")\n\nLast paragraph');
    expect(nodes('image')[0].attrs).toMatchObject({ alt: 'Alt', title: 'A title' });
    expect(inlineImages()).toHaveLength(0);
    appendToLastBlock('!');
    expect(save()).toBe('![Alt](images/a.png "A title")\n\nLast paragraph!');

    editor.commands.setNodeSelection(0);
    editor.commands.updateAttributes('image', { width: '120' });
    open(save());
    expect(nodes('image')[0].attrs).toMatchObject({ alt: 'Alt', title: 'A title', width: 120 });
    expect(marks('link')).toHaveLength(0);
  });

  it('keeps a row of unlinked images as block images', () => {
    open('![a](images/a.png)\n![b](images/b.png)\n\nLast');
    expect(nodes('image')).toHaveLength(2);
    expect(inlineImages()).toHaveLength(0);
    appendToLastBlock('!');
    open(save());
    expect(nodes('image').map((image) => image.attrs.alt)).toEqual(['a', 'b']);
    expect(inlineImages()).toHaveLength(0);
  });
});

describe('typing next to a link', () => {
  it('types plain text right after a linked badge at the end of a paragraph', () => {
    open('[![CI](ci.svg)](https://ci.example/run)');
    typeAt(endOfLastBlock(), ' passing');
    expect(save()).toBe('[![CI](ci.svg)](https://ci.example/run) passing');
  });

  it('types plain text right after a linked badge followed by text', () => {
    open('[![A](a.svg)](https://a.example) tail');
    typeAt(afterFirstInlineImage(), 'X');
    expect(save()).toBe('[![A](a.svg)](https://a.example)X tail');
  });

  it('still carries a text link on as it is typed after', () => {
    open('[text](https://t.example)');
    typeAt(endOfLastBlock(), '!');
    expect(save()).toBe('[text!](https://t.example)');
  });
});

describe('an image under a list step', () => {
  const step = (img: string) => `- step one\n\n  ${img}\n- step two`;

  it('opens an aligned, resized image from a 2.12 note as a block image and saves it unchanged', () => {
    const note = step('<img src="a.png" alt="a" width="300" data-alignment="right">');
    open(note);
    expect(nodes('inlineImage')).toHaveLength(0);
    expect(nodes('image')[0].attrs).toMatchObject({ src: 'a.png', width: 300, alignment: 'right' });
    expect(save()).toBe(note);
    appendToLastBlock('!');
    expect(save()).toBe(`${note}!`);
  });

  it('keeps the alignment of an image with no width through a save with no edit', () => {
    const note = step('<img src="a.png" alt="a" data-alignment="left">');
    open(note);
    expect(nodes('image')[0].attrs).toMatchObject({ alignment: 'left' });
    expect(save()).toBe(note);
  });

  it('keeps a Markdown image under a step as a block image', () => {
    const note = step('![a](a.png)');
    open(note);
    expect(nodes('inlineImage')).toHaveLength(0);
    expect(nodes('image')).toHaveLength(1);
    expect(save()).toBe(note);
  });

  it.each([
    ['aligned', { alignment: 'right' }, { alignment: 'right' }],
    ['resized', { width: 240 }, { width: 240, alignment: 'center' }],
  ])('keeps a newly inserted %s image under the step it follows', (_, attrs, expected) => {
    open('- step one\n- step two');
    const firstParagraph = nodes('paragraph')[0];
    let end = -1;
    editor.state.doc.descendants((node, pos) => {
      if (end < 0 && node === firstParagraph) end = pos + node.nodeSize - 1;
    });
    editor.commands.setTextSelection(end);
    editor.commands.setImage({ src: 'a.png', alt: 'shot' });
    editor.commands.updateAttributes('image', attrs);

    const saved = save();
    open(saved);
    expect(nodes('inlineImage')).toHaveLength(0);
    expect(nodes('image')[0].attrs).toMatchObject({ src: 'a.png', alt: 'shot', ...expected });
    expect(nodes('listItem')).toHaveLength(2);
    expect(nodes('listItem')[0].textContent).toBe('step one');
    expect(save()).toBe(saved);
  });

  it('still treats an image beside the text of a tight list item as inline', () => {
    open('- item ![i](i.png) text\n- two');
    expect(nodes('inlineImage')).toHaveLength(1);
    expect(save()).toBe('- item ![i](i.png) text\n- two');
  });
});

describe('an image alone in a table cell', () => {
  it('keeps the image through a save', () => {
    const note = '| a | b |\n| --- | --- |\n| ![a](a.png) | x |';
    open(note);
    expect(nodes('inlineImage')[0].attrs).toMatchObject({ src: 'a.png', alt: 'a' });
    expect(save()).toBe(note);
    appendToLastBlock('!');
    expect(save()).toBe('| a | b |\n| --- | --- |\n| ![a](a.png) | x! |');
  });

  it('keeps a sized image alone in a cell', () => {
    const note = '| a | b |\n| --- | --- |\n| <img src="a.png" alt="a" width="40"> | x |';
    open(note);
    appendToLastBlock('!');
    expect(save()).toBe('| a | b |\n| --- | --- |\n| <img src="a.png" alt="a" width="40"> | x! |');
  });
});

describe('an image on its own line right under a list step, as 2.12 saved it', () => {
  const lazy = (img: string) => `- step one\n  ${img}\n- step two`;

  it.each([
    [
      'an HTML image with a width and alignment',
      '<img src="a.png" alt="a" width="300" data-alignment="right">',
      { width: 300, alignment: 'right' },
    ],
    [
      'an HTML image with an alignment and no width',
      '<img src="a.png" alt="a" data-alignment="right">',
      { alignment: 'right' },
    ],
    ['a Markdown image', '![a](a.png)', { alignment: 'center' }],
  ])('opens %s as a block image and keeps it through edits', (_, img, attrs) => {
    const note = lazy(img);
    open(note);
    expect(nodes('inlineImage')).toHaveLength(0);
    expect(nodes('image')[0].attrs).toMatchObject({ src: 'a.png', alt: 'a', ...attrs });
    expect(nodes('listItem')[0].textContent).toBe('step one');
    expect(save()).toBe(note);

    appendToLastBlock('!');
    const saved = save();
    open(saved);
    expect(nodes('inlineImage')).toHaveLength(0);
    expect(nodes('image')[0].attrs).toMatchObject({ src: 'a.png', alt: 'a', ...attrs });
    expect(nodes('listItem')[1].textContent).toBe('step two!');
  });

  it.each([
    ['after the text', '- step one ![a](a.png)\n- step two'],
    ['before the text', '- ![a](a.png) step one\n- step two'],
    ['in the second line of the step', '- step one\n  more ![a](a.png) text\n- step two'],
    ['at the end of the second line', '- step one\n  more ![a](a.png)\n- step two'],
    ['that starts the step, with text on the next line', '- ![a](a.png)\n  step text\n- next'],
  ])('still shows an image %s in the step as inline', (_, note) => {
    open(note);
    expect(nodes('image')).toHaveLength(0);
    expect(nodes('inlineImage')).toHaveLength(1);
    appendToLastBlock('!');
    expect(save()).toBe(`${note}!`);
  });
});

describe('two images on their own lines under a list step', () => {
  it('saves them as written when nothing changed', () => {
    const note = '- step one\n  ![a](a.png)\n  ![b](b.png)\n- step two';
    open(note);
    expect(nodes('image')).toHaveLength(2);
    expect(save()).toBe(note);
  });
});

describe('an image on its own line under a step in a loose list', () => {
  const images = [
    [
      'an HTML image with a width and alignment',
      '<img src="a.png" alt="a" width="300" data-alignment="right">',
      { width: 300, alignment: 'right' },
    ],
    [
      'an HTML image with an alignment and no width',
      '<img src="a.png" alt="a" data-alignment="right">',
      { alignment: 'right' },
    ],
    ['a Markdown image', '![a](a.png)', { alignment: 'center' }],
  ] as const;
  const lists = [
    [
      'bulleted',
      (img: string) => `- step one\n  ${img}\n\n- step two`,
      (note: string) => `${note}!`,
    ],
    [
      'ordered',
      (img: string) => `1. step one\n   ${img}\n\n2. step two`,
      (note: string) => `${note}!`,
    ],
    [
      'last item',
      (img: string) => `- one\n\n- step one\n  ${img}`,
      (note: string) => note.replace('- step one\n', '- step one!\n'),
    ],
  ] as const;
  const cases = lists.flatMap(([list, make, edited]) =>
    images.map(([kind, img, attrs]) => [list, kind, make(img), edited, attrs] as const)
  );

  it.each(cases)(
    'opens %s, %s as a block image, saves it as written and keeps it through an edit',
    (_, __, note, edited, attrs) => {
      open(note);
      expect(nodes('inlineImage')).toHaveLength(0);
      expect(nodes('image')[0].attrs).toMatchObject({ src: 'a.png', alt: 'a', ...attrs });
      expect(save()).toBe(note);

      let stepEnd = -1;
      editor.state.doc.descendants((node, pos) => {
        if (node.type.name === 'paragraph' && node.textContent === 'step one')
          stepEnd = pos + node.nodeSize - 1;
      });
      if (edited(note).endsWith('!')) appendToLastBlock('!');
      else editor.view.dispatch(editor.state.tr.insertText('!', stepEnd));
      expect(save()).toBe(edited(note));

      open(save());
      expect(nodes('inlineImage')).toHaveLength(0);
      expect(nodes('image')[0].attrs).toMatchObject({ src: 'a.png', alt: 'a', ...attrs });
      expect(save()).toBe(edited(note));
    }
  );

  it('keeps a newly inserted aligned image under its step, and the list loose', () => {
    open('- step one\n\n- step two');
    const first = nodes('paragraph')[0];
    let end = -1;
    editor.state.doc.descendants((node, pos) => {
      if (end < 0 && node === first) end = pos + node.nodeSize - 1;
    });
    editor.commands.setTextSelection(end);
    editor.commands.setImage({ src: 'a.png', alt: 'shot' });
    editor.commands.updateAttributes('image', { alignment: 'right' });

    const written =
      '- step one\n  <img src="a.png" alt="shot" data-alignment="right">\n\n- step two';
    expect(save()).toBe(written);
    open(written);
    expect(nodes('inlineImage')).toHaveLength(0);
    expect(nodes('image')[0].attrs).toMatchObject({ alt: 'shot', alignment: 'right' });
    expect(save()).toBe(written);
  });

  it.each([
    ['after the text', '- step one ![a](a.png)\n\n- step two'],
    ['in the second line', '- step one\n  more ![a](a.png) text\n\n- step two'],
    ['that starts the step', '- ![a](a.png)\n  step text\n\n- next'],
  ])('still shows an image %s in a loose step as inline', (_, note) => {
    open(note);
    expect(nodes('image')).toHaveLength(0);
    expect(nodes('inlineImage')).toHaveLength(1);
    expect(save()).toBe(note);
    appendToLastBlock('!');
    expect(save()).toBe(`${note}!`);
  });

  it('keeps an inline image after a line break in a loose step inline', () => {
    open('- step one\n\n- step two');
    const first = nodes('paragraph')[0];
    let end = -1;
    editor.state.doc.descendants((node, pos) => {
      if (end < 0 && node === first) end = pos + node.nodeSize - 1;
    });
    editor.commands.setTextSelection(end);
    editor.commands.setHardBreak();
    editor.commands.insertContent({ type: 'inlineImage', attrs: { src: 'a.png', alt: 'a' } });
    const saved = save();
    open(saved);
    expect(nodes('image')).toHaveLength(0);
    expect(nodes('inlineImage')).toHaveLength(1);
    expect(save()).toBe(saved);
  });
});

describe('an image after a hard line break in a step', () => {
  it.each([
    ['tight', '- step one\\\n  ![a](a.png)\n- step two'],
    ['loose', '- step one\\\n  ![a](a.png)\n\n- step two'],
  ])('stays inline in a %s list and saves as written', (_, note) => {
    open(note);
    expect(nodes('inlineImage')).toHaveLength(1);
    expect(save()).toBe(note);
    appendToLastBlock('!');
    open(save());
    expect(nodes('inlineImage')).toHaveLength(1);
  });
});
