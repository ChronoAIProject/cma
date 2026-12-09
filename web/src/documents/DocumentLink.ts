import Link, { isAllowedUri } from '@tiptap/extension-link';
import { Lexer } from 'marked';
import { bareLinkPrefix } from './documentLinkBoundary';
import { documentAutolink } from './documentAutolink';

export const DocumentLink = Link.extend({
  markdownTokenizer: {
    name: 'documentBareLink',
    level: 'inline',
    start: (source) => source.search(/(?:https?:\/\/|ftp:\/\/|www\.)/i),
    tokenize(source) {
      if (!/^(?:https?:\/\/|ftp:\/\/|www\.)/i.test(source)) return undefined;
      const token = Lexer.lexInline(bareLinkPrefix(source), { gfm: true })[0];
      return token?.type === 'link' ? token : undefined;
    },
  },
  parseMarkdown(token, helpers) {
    const content = helpers.parseInline(token.tokens ?? []).map((node) => ({
      ...node,
      ...(node.marks ? { marks: node.marks.filter((mark) => mark.type !== 'link') } : {}),
    }));
    return helpers.applyMark('link', content, { href: token.href, title: token.title || null });
  },
  renderMarkdown(node, helpers, context) {
    // Escape delimiters before the link serializer inserts the destination and title.
    const href = String(node.attrs?.href ?? '').replace(/[\\()]/g, '\\$&');
    const title = String(node.attrs?.title ?? '').replace(/[\\"]/g, '\\$&');
    return (
      this.parent?.({ ...node, attrs: { ...node.attrs, href, title } }, helpers, context) ?? ''
    );
  },
  addPasteRules: () => [],
  addProseMirrorPlugins() {
    const { protocols, defaultProtocol, isAllowedUri: validate, shouldAutoLink } = this.options;
    return [
      ...(this.parent?.() ?? []),
      documentAutolink({
        editor: this.editor,
        type: this.type,
        defaultProtocol,
        shouldAutoLink,
        validate: (href) =>
          validate(href, {
            defaultValidate: (url) => !!isAllowedUri(url, protocols),
            protocols,
            defaultProtocol,
          }),
      }),
    ];
  },
}).configure({
  autolink: false,
  linkOnPaste: false,
  openOnClick: 'whenNotEditable',
  // Links inside contenteditable need an explicit tab stop.
  HTMLAttributes: { rel: 'noopener noreferrer', target: '_blank', tabindex: '0' },
});
