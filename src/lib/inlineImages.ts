/**
 * Which images sit in a line of text rather than on a block of their own, and
 * how such an image is written back. The editor parses and saves by the same
 * test, so an image opens as the node it is saved from.
 */

const TEXT_BLOCK = /^(?:P|LI|TD|TH|H[1-6])$/;
const BLOCK = /^(?:P|LI|TD|TH|H[1-6]|BLOCKQUOTE|DIV|PRE|UL|OL|TABLE|BODY)$/;

/** An image inside a link, or sharing its paragraph, item, cell or heading with text. */
export function isInlineImage(image: Element): boolean {
  let block = image.parentElement;
  while (block && !BLOCK.test(block.nodeName)) {
    if (block.nodeName === 'A') return true;
    block = block.parentElement;
  }
  if (!block || !TEXT_BLOCK.test(block.nodeName)) return false;
  if (block.textContent?.trim()) return true;
  return Array.from(block.querySelectorAll('*')).some(
    (element) => element.nodeName !== 'IMG' && element.nodeName !== 'BR'
  );
}

/** `![alt](src "title")`, escaped so markdown-it reads back the same three values. */
export function inlineImageMarkdown(src: string, alt: string, title: string | null): string {
  const label = alt.replace(/[\\[\]]/g, '\\$&');
  const destination =
    /[\s()<>]/.test(src) || src === '' ? `<${src.replace(/[<>]/g, encodeURIComponent)}>` : src;
  const quoted = title ? ` "${title.replace(/["\\]/g, '\\$&')}"` : '';
  return `![${label}](${destination}${quoted})`;
}
