import { Extension, generateHTML, PasteRule, type Extensions } from '@tiptap/core';
import StarterKit from '@tiptap/starter-kit';
import { Fragment, Slice } from '@tiptap/pm/model';
import { Plugin } from '@tiptap/pm/state';

export const documentStarterKit = (extensions: () => Extensions) =>
  StarterKit.extend({
    addExtensions() {
      return this.parent!().map((extension) => {
        switch (extension.name) {
          case 'heading':
            return extension.extend({
              renderMarkdown(node, helpers, context) {
                // Keep the heading marker even when there is no inline content.
                return this.parent!({ ...node, content: node.content ?? [] }, helpers, context);
              },
            });
          case 'code':
            return extension.extend({
              addPasteRules() {
                return this.parent!().map(
                  (rule) =>
                    new PasteRule({
                      find: rule.find,
                      handler: (context) => {
                        const { state, range } = context;
                        // Code imported with an existing mark already has literal text.
                        if (
                          !state.doc.rangeHasMark(range.from, range.to, state.schema.marks.code!)
                        ) {
                          return rule.handler(context);
                        }
                      },
                    }),
                );
              },
            });
          case 'orderedList':
            return extension.extend({
              renderMarkdown(node, helpers, context) {
                // Tiptap's Markdown list codec replaces a zero start with one.
                if (node.attrs?.start !== 0) return this.parent!(node, helpers, context);
                const html = generateHTML({ type: 'doc', content: [node] }, extensions());
                return html.replaceAll('\n', '&#10;');
              },
            });
          default:
            return extension;
        }
      });
    },
  });

export const DocumentClipboard = Extension.create({
  name: 'documentClipboard',
  addProseMirrorPlugins() {
    return [
      new Plugin({
        props: {
          clipboardTextParser(text, context) {
            const { schema } = context.doc.type;
            const marks = context.marks();
            // Each newline is one Enter, including the ones between empty lines.
            const paragraphs = text
              .split(/\r\n?|\n/)
              .map((line) =>
                schema.nodes.paragraph!.create(null, line ? schema.text(line, marks) : null),
              );
            return Slice.maxOpen(Fragment.fromArray(paragraphs));
          },
        },
      }),
    ];
  },
});
