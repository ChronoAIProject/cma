import { getHTMLFromFragment, getSchema, type Extensions } from '@tiptap/core';
import { Table } from '@tiptap/extension-table';
import { Fragment, type Schema } from '@tiptap/pm/model';

export function documentTable(extensions: () => Extensions) {
  let schema: Schema | undefined;
  return Table.extend({
    renderMarkdown(node) {
      // Pipe tables cannot preserve cell spans, column widths, or block structure.
      schema ??= getSchema(extensions());
      const table = schema.nodeFromJSON(node);
      const html = getHTMLFromFragment(Fragment.from(table), schema);
      // Keep cell content from introducing a blank line that ends the HTML block.
      return '\n' + html.replaceAll('\n', '&#10;') + '\n';
    },
  }).configure({ resizable: true });
}
