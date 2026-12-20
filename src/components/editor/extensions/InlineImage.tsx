/**
 * An image in a line of text: a badge, an icon mid-sentence, a picture inside a
 * link. The Link mark wraps it like text, so a click is the editor's link click.
 * A picture on its own line stays the resizable block `image`.
 */

import { Node, mergeAttributes } from '@tiptap/core';
import { NodeViewWrapper, ReactNodeViewRenderer, type NodeViewProps } from '@tiptap/react';
import { useState } from 'react';
import { useForgeImageSrc } from '@/lib/forgeImages';
import { isInlineImage } from '@/lib/inlineImages';
import { isLooseId } from '@/lib/looseId';
import { useNoteStore } from '@/stores/noteStore';

function InlineImageView({ node, selected }: NodeViewProps) {
  const { src, alt, title, width } = node.attrs;
  const inForge = useNoteStore((state) => !isLooseId(state.activeTabId));
  const displaySrc = useForgeImageSrc(src ?? '', inForge);
  const [failedSrc, setFailedSrc] = useState<string | null>(null);
  const failed = failedSrc === displaySrc;
  const outline = selected ? '2px solid var(--text-primary)' : undefined;

  return (
    <NodeViewWrapper as="span" style={{ display: 'inline' }}>
      {failed || !displaySrc ? (
        <span
          style={{ color: 'var(--text-secondary)', outline, outlineOffset: 2 }}
          title={title ?? undefined}
        >
          {alt || title || src}
        </span>
      ) : (
        <img
          src={displaySrc}
          alt={alt ?? ''}
          title={title ?? undefined}
          width={width ?? undefined}
          draggable={false}
          onError={() => setFailedSrc(displaySrc)}
          style={{
            maxWidth: '100%',
            height: 'auto',
            verticalAlign: 'middle',
            userSelect: 'none',
            WebkitUserSelect: 'none',
            outline,
            outlineOffset: 2,
          }}
        />
      )}
    </NodeViewWrapper>
  );
}

export const InlineImage = Node.create({
  name: 'inlineImage',
  inline: true,
  group: 'inline',
  atom: true,
  selectable: true,
  draggable: false,

  addAttributes() {
    return {
      src: { default: null },
      alt: { default: null },
      title: { default: null },
      width: { default: null },
    };
  },

  parseHTML() {
    return [
      {
        tag: 'img[src]',
        priority: 60,
        getAttrs: (element) => (isInlineImage(element) ? null : false),
      },
    ];
  },

  renderHTML({ HTMLAttributes }) {
    return ['img', mergeAttributes(HTMLAttributes)];
  },

  addNodeView() {
    return ReactNodeViewRenderer(InlineImageView, { as: 'span' });
  },
});
