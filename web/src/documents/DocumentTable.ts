import { getHTMLFromFragment, getSchema, type Extensions } from '@tiptap/core';
import { Table } from '@tiptap/extension-table';
import { Fragment, type Schema } from '@tiptap/pm/model';

export function documentTable(extensions: () => Extensions) {
  let schema: Schema | undefined;
  return Table.extend({
    renderMarkdown(node, helpers, context) {
      const merged = node.content?.some((row) =>
        row.content?.some((cell) => cell.attrs?.colspan > 1 || cell.attrs?.rowspan > 1),
      );
      if (!merged) return this.parent!(node, helpers, context);

      // GFM table rows have no span syntax. The document schema also reads HTML tables.
      schema ??= getSchema(extensions());
      const table = schema.nodeFromJSON(node);
      const html = getHTMLFromFragment(Fragment.from(table), schema);
      // Keep cell content from introducing a blank line that ends the HTML block.
      return '\n' + html.replaceAll('\n', '&#10;') + '\n';
    },
  }).configure({ resizable: true });
}
