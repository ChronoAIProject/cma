import { Extension, PasteRule } from '@tiptap/core';
import StarterKit from '@tiptap/starter-kit';
import { Fragment, Slice } from '@tiptap/pm/model';
import { Plugin } from '@tiptap/pm/state';

export const DocumentStarterKit = StarterKit.extend({
  addExtensions() {
    return (
      this.parent?.().map((extension) =>
        extension.name === 'heading'
          ? extension.extend({
              renderMarkdown(node, helpers, context) {
                // Keep the heading marker even when there is no inline content.
                return (
                  this.parent?.({ ...node, content: node.content ?? [] }, helpers, context) ?? ''
                );
              },
            })
          : extension.name === 'code'
            ? extension.extend({
                addPasteRules() {
                  return (this.parent?.() ?? []).map(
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
              })
            : extension.name === 'hardBreak'
              ? extension.extend({
                  // Consecutive Markdown break lines can terminate an ordered-list item.
                  renderMarkdown: () => '<br>',
                })
              : extension,
      ) ?? []
    );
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
