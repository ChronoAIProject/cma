import { Mark, Node, createInlineMarkdownSpec, generateHTML, type Extensions } from '@tiptap/core';
import { Markdown } from '@tiptap/markdown';
import { TableKit } from '@tiptap/extension-table';
import { OrderedList } from '@tiptap/extension-list';
import type { Node as ProseMirrorNode } from '@tiptap/pm/model';
import Image from '@tiptap/extension-image';
import Paragraph from '@tiptap/extension-paragraph';
import TaskList from '@tiptap/extension-task-list';
import { DetailsContent, DetailsSummary } from '@tiptap/extension-details';
import { DocumentClipboard, DocumentStarterKit } from './DocumentClipboard';
import { documentTable } from './DocumentTable';
import { DocumentCodeBlock } from './DocumentCodeBlock';
import { DocumentLink } from './DocumentLink';
import { DocumentTaskItem } from './DocumentTaskItem';
import { DocumentDetails } from './DocumentDetails';
import { decodeHtmlEntities, encodeHtmlEntities } from '@tiptap/core';

export function safeDocumentImage(value: string): string | undefined {
  if (
    /^data:image\/(png|jpeg|gif|webp);base64,[a-z0-9+/=]+$/i.test(value) &&
    value.length <= 900_000
  )
    return value;
  try {
    const url = new URL(value);
    if (url.protocol === 'https:' || url.protocol === 'http:') return value;
  } catch {
    /* Not a supported image. */
  }
  return undefined;
}
const font = (value: unknown) =>
  ['sans', 'serif', 'mono'].includes(String(value)) ? String(value) : 'sans';
export const DocumentFont = Mark.create({
  name: 'documentFont',
  addAttributes: () => ({
    family: {
      default: 'sans',
      parseHTML: (element) => font(element.dataset.font),
      renderHTML: (attributes) => ({ 'data-font': font(attributes.family) }),
    },
  }),
  parseHTML: () => [{ tag: 'span[data-font]' }],
  renderHTML: ({ HTMLAttributes }) => ['span', HTMLAttributes, 0],
  markdownTokenName: 'documentFont',
  markdownTokenizer: {
    name: 'documentFont',
    level: 'inline',
    start: (source) => source.indexOf('[font '),
    tokenize(source, _tokens, lexer) {
      const match = /^\[font family="(sans|serif|mono)"\]([\s\S]*?)\[\/font\]/.exec(source);
      if (!match) return undefined;
      return {
        type: 'documentFont',
        raw: match[0],
        family: match[1],
        tokens: lexer.inlineTokens(match[2] ?? ''),
      };
    },
  },
  parseMarkdown: (token, helpers) =>
    helpers.applyMark('documentFont', helpers.parseInline(token.tokens ?? []), {
      family: font(token.family),
    }),
  renderMarkdown: (node, helpers) =>
    `[font family="${font(node.attrs?.family)}"]${helpers.renderChildren(node)}[/font]`,
});
const dateLabel = (node: ProseMirrorNode) => String(node.attrs.value);
export const DocumentDate = Node.create({
  name: 'date',
  group: 'inline',
  inline: true,
  atom: true,
  addAttributes: () => ({
    value: { default: '', parseHTML: (element) => element.getAttribute('datetime') },
  }),
  parseHTML: () => [{ tag: 'time[datetime]' }],
  extendNodeSchema: (extension) => (extension.name === 'date' ? { leafText: dateLabel } : {}),
  renderHTML: ({ node }) => ['time', { datetime: dateLabel(node) }, dateLabel(node)],
  ...createInlineMarkdownSpec({
    nodeName: 'date',
    selfClosing: true,
    allowedAttributes: ['value'],
  }),
});
const SafeImage = Image.extend({
  parseHTML: () => [
    {
      tag: 'img[src]',
      getAttrs: (element) => (safeDocumentImage(element.getAttribute('src') ?? '') ? {} : false),
    },
  ],
  renderHTML: ({ node }) => [
    'img',
    {
      src: safeDocumentImage(String(node.attrs.src)),
      alt: String(node.attrs.alt ?? ''),
      title: String(node.attrs.title ?? ''),
      loading: 'lazy',
      referrerpolicy: 'no-referrer',
    },
  ],
  renderMarkdown(node, helpers, context) {
    // Entities keep brackets and literal backslashes out of the image label grammar.
    const alt = encodeHtmlEntities(String(node.attrs?.alt ?? '')).replace(
      /[[\]\\\r\n]/g,
      (character) => '&#' + character.charCodeAt(0) + ';',
    );
    return this.parent?.({ ...node, attrs: { ...node.attrs, alt } }, helpers, context) ?? '';
  },
  parseMarkdown: (token, helpers) =>
    safeDocumentImage(String(token.href ?? ''))
      ? helpers.createNode('image', {
          src: token.href,
          title: token.title,
          alt: decodeHtmlEntities(String(token.text ?? '')),
        })
      : helpers.createTextNode(String(token.text ?? 'Image')),
});
export function documentExtensions(): Extensions {
  const extensions: Extensions = [
    DocumentStarterKit.configure({
      codeBlock: false,
      heading: { HTMLAttributes: { tabindex: '-1' } },
      link: false,
      orderedList: false,
      paragraph: false,
    }),
    OrderedList.extend({
      renderMarkdown(node, helpers, context) {
        if (node.attrs?.start !== 0) return this.parent!(node, helpers, context);
        // The Markdown codec normalizes zero to one. The HTML reader preserves start.
        const html = generateHTML({ type: 'doc', content: [node] }, extensions);
        return html.replaceAll('\n', '&#10;');
      },
    }),
    Paragraph.extend({
      renderMarkdown(node, helpers, context) {
        // Markdown emphasis delimiters can be ambiguous next to punctuation within a word.
        if (
          node.content?.some(
            ({ text, marks }) =>
              text &&
              /^\s*[\p{P}\p{S}]|[\p{P}\p{S}]\s*$/u.test(text) &&
              marks?.some(({ type }) => type === 'bold' || type === 'italic'),
          )
        ) {
          return generateHTML({ type: 'doc', content: [node] }, extensions)
            .replace(/^<p>/, '<p style="white-space: pre-wrap">')
            .replaceAll('\n', '&#10;');
        }
        // Protect literal paragraph text from Markdown's block syntax.
        return (this.parent?.(node, helpers, context) ?? '')
          .replace(/^ (?= {3})/gm, '&#32;')
          .replace(
            /^( {0,3})(#(?=#{0,5}(?:[ \t]|$))|-(?=[ \t]|-+[ \t]*$|$)|=(?==*[ \t]*$))/gm,
            '$1\\$2',
          );
      },
    }),
    DocumentCodeBlock,
    DocumentLink,
    DocumentClipboard,
    Markdown,
    TableKit.configure({ table: false }),
    documentTable(() => extensions),
    SafeImage.configure({ allowBase64: true }),
    TaskList,
    DocumentTaskItem,
    DocumentDetails.configure({ persist: true }),
    DetailsSummary,
    DetailsContent,
    DocumentFont,
    DocumentDate,
  ];
  return extensions;
}
