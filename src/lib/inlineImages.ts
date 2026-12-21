/**
 * Which images sit in a line of text rather than on a block of their own, and
 * how such an image is written back. The editor parses and saves by the same
 * test, so an image opens as the node it is saved from.
 */

const TEXT_BLOCK = /^(?:P|LI|TD|TH|H[1-6])$/;
const BLOCK = /^(?:P|LI|TD|TH|H[1-6]|BLOCKQUOTE|DIV|PRE|UL|OL|TABLE|BODY)$/;
const SIBLING_BLOCK = /^(?:P|H[1-6]|BLOCKQUOTE|DIV|PRE|UL|OL|TABLE|HR|FIGURE)$/;

/**
 * An image inside a link or a table cell, or sharing its paragraph, item or
 * heading with text. Only the image's own siblings count: in
 * `<li><p>step</p><img></li>` the step's text is in another block, so the
 * image stands on its own.
 */
export function isInlineImage(image: Element): boolean {
  let block = image.parentElement;
  let wrapped = false;
  while (block && !BLOCK.test(block.nodeName)) {
    if (block.nodeName === 'A') return true;
    wrapped = true;
    block = block.parentElement;
  }
  if (!block || !TEXT_BLOCK.test(block.nodeName)) return false;
  // A table cell holds only paragraphs, so a block image there would be dropped.
  const cell = block.nodeName === 'P' ? block.parentElement : block;
  if (wrapped || cell?.nodeName === 'TD' || cell?.nodeName === 'TH') return true;
  // A loose list wraps the step in a paragraph; the image line is still its own.
  const inStep = block.nodeName === 'LI' || block.parentElement?.nodeName === 'LI';
  if (inStep && underStepText(image))
    return sharesLine(image, 'previousSibling') || sharesLine(image, 'nextSibling');
  return Array.from(block.childNodes).some((child) => {
    if (child === image) return false;
    if (child.nodeType === 3) return Boolean(child.textContent?.trim());
    if (child.nodeType !== 1) return false;
    return !/^(?:IMG|BR)$/.test(child.nodeName) && !SIBLING_BLOCK.test(child.nodeName);
  });
}

/** Whether the step's own text or blocks come before the image in its list item. */
function underStepText(image: Element): boolean {
  for (let node = image.previousSibling; node; node = node.previousSibling) {
    if (node.nodeType === 3 ? node.textContent?.trim() : node.nodeName !== 'IMG') return true;
  }
  return false;
}

/**
 * Whether text sits on the image's own line in a list item. 2.12 saved an
 * image under a step on the next line with no blank line before it, which
 * reads back as `<li>step\n<img></li>`: a picture on a line of its own.
 */
function sharesLine(image: Element, step: 'previousSibling' | 'nextSibling'): boolean {
  for (let node = image[step]; node; node = node[step]) {
    if (node.nodeType === 3) {
      const lines = (node.textContent ?? '').split('\n');
      const near = step === 'previousSibling' ? lines[lines.length - 1] : lines[0];
      if (near.trim()) return true;
      if (lines.length > 1) {
        // markdown-it writes a hard break as `<br>\n`: the newline is not a new line.
        const afterBreak = step === 'previousSibling' && node.previousSibling?.nodeName === 'BR';
        return afterBreak && !lines.slice(0, -1).join('').trim();
      }
    } else if (node.nodeType === 1) {
      // A hard break keeps the image in the step's paragraph, as the editor holds it.
      if (node.nodeName === 'BR') return true;
      if (SIBLING_BLOCK.test(node.nodeName)) return false;
      if (node.nodeName !== 'IMG') return true;
    }
  }
  return false;
}

/** `![alt](src "title")`, escaped so markdown-it reads back the same three values. */
export function inlineImageMarkdown(src: string, alt: string, title: string | null): string {
  const label = alt.replace(/[\\[\]]/g, '\\$&');
  const destination =
    /[\s()<>]/.test(src) || src === '' ? `<${src.replace(/[<>]/g, encodeURIComponent)}>` : src;
  const quoted = title ? ` "${title.replace(/["\\]/g, '\\$&')}"` : '';
  return `![${label}](${destination}${quoted})`;
}
