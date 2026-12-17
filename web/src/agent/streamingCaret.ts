import type { Element, ElementContent, Root } from 'hast';
import type { Plugin } from 'unified';

const phrasingContainers = new Set([
  'p',
  'h1',
  'h2',
  'h3',
  'h4',
  'h5',
  'h6',
  'li',
  'td',
  'th',
  'code',
]);
const structuralContainers = new Set([
  'blockquote',
  'ul',
  'ol',
  'li',
  'table',
  'thead',
  'tbody',
  'tfoot',
  'tr',
  'pre',
]);

type Tail = { parent: Root | Element; node: ElementContent };

function lastContent(parent: Root | Element): Tail | undefined {
  for (let index = parent.children.length - 1; index >= 0; index--) {
    const node = parent.children[index];
    if (!node || node.type === 'comment' || node.type === 'doctype') continue;
    if (node.type === 'text' && !node.value.trim()) continue;
    return { parent, node };
  }
}

function tailText(node: ElementContent, mediaLink: (href: string) => boolean): boolean {
  if (node.type === 'text') return Boolean(node.value.trim());
  if (node.type !== 'element' || /^(img|hr|input|br)$/.test(node.tagName)) return false;
  if (
    node.tagName === 'a' &&
    typeof node.properties.href === 'string' &&
    mediaLink(node.properties.href)
  )
    return false;
  const tail = lastContent(node);
  return tail !== undefined && tailText(tail.node, mediaLink);
}

/** Attach to the rendered text tail without putting a phrasing node in a list or table. */
export const streamingCaret: Plugin<[(href: string) => boolean], Root> = (mediaLink) => (tree) => {
  let tail = lastContent(tree);
  while (
    tail?.node.type === 'element' &&
    (structuralContainers.has(tail.node.tagName) || phrasingContainers.has(tail.node.tagName))
  ) {
    tail = lastContent(tail.node);
  }
  if (!tail || tail.parent.type !== 'element' || !phrasingContainers.has(tail.parent.tagName))
    return;
  const { parent, node } = tail;
  if (!tailText(node, mediaLink)) return;
  const index = parent.children.indexOf(node);
  const caret: Element = {
    type: 'element',
    tagName: 'span',
    properties: { dataStreamingCaret: '', ariaHidden: 'true' },
    children: [],
  };
  if (parent.tagName === 'code' && node.type === 'text') {
    const text = node.value.trimEnd();
    const ending = node.value.slice(text.length);
    node.value = text;
    parent.children.splice(index + 1, 0, caret, { type: 'text', value: ending });
  } else {
    parent.children.splice(index + 1, 0, caret);
  }
};
