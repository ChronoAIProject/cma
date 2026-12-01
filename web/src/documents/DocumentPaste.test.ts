import { afterEach, expect, it } from 'vitest';
import { Editor } from '@tiptap/core';
import { documentExtensions } from './DocumentExtensions';

const editors: Editor[] = [];
const pasteEvent = () => new Event('paste') as ClipboardEvent;

function open(content = '') {
  const editor = new Editor({
    element: document.createElement('div'),
    extensions: documentExtensions(),
    content,
    contentType: 'markdown',
  });
  editors.push(editor);
  return editor;
}

afterEach(() => editors.splice(0).forEach((editor) => editor.destroy()));

it.each(['const value = `delta`', 'quote `one` and \\`two\\`', '``one``'])(
  'preserves literal inline-code content through rich paste and reload (%s)',
  (text) => {
    const editor = open();
    editor.view.pasteHTML('<p>Second <code>' + text + '</code> end.</p>', pasteEvent());
    expect(editor.view.dom.querySelector('code')?.textContent).toBe(text);
    expect(open(editor.getMarkdown()).view.dom.querySelector('code')?.textContent).toBe(text);
  },
);

it.each(['\n', '\r\n', '\r'])('keeps every paragraph break in pasted text (%j)', (newline) => {
  const editor = open();
  editor.view.pasteText(['first', '', '', 'last', 'end'].join(newline), pasteEvent());
  for (const instance of [editor, open(editor.getMarkdown())]) {
    expect(Array.from(instance.view.dom.querySelectorAll('p'), (p) => p.textContent)).toEqual([
      'first',
      '',
      '',
      'last',
      'end',
    ]);
  }
});

it('joins the ends of a multiline paste to the surrounding paragraph', () => {
  const editor = open('prefix suffix');
  editor.commands.setTextSelection(8);
  editor.view.pasteText('first\n\nlast', pasteEvent());
  const restored = open(editor.getMarkdown());
  expect(Array.from(restored.view.dom.querySelectorAll('p'), (p) => p.textContent)).toEqual([
    'prefix first',
    '',
    'lastsuffix',
  ]);
});

it('still recognizes unformatted inline-code syntax during paste', () => {
  const editor = open();
  editor.view.pasteHTML('<p><code>quote `one`</code> and `format`</p>', pasteEvent());
  expect(Array.from(editor.view.dom.querySelectorAll('code'), (code) => code.textContent)).toEqual([
    'quote `one`',
    'format',
  ]);
});

it('retains column positions and spans in a pasted table after Markdown serialization', () => {
  const editor = open();
  editor.view.pasteHTML(
    '<table><tr><th colspan="2">Group</th></tr><tr><th>A</th><th>B</th></tr>' +
      '<tr><td rowspan="2"><strong>Region</strong></td><td>one</td></tr>' +
      '<tr><td>two<br>with a | pipe</td></tr></table>',
    pasteEvent(),
  );
  for (const instance of [editor, open(editor.getMarkdown())]) {
    const table = instance.view.dom.querySelector('table')!;
    expect(
      Array.from(table.rows, (row) => Array.from(row.cells, (cell) => cell.textContent)),
    ).toEqual([['Group'], ['A', 'B'], ['Region', 'one'], ['twowith a | pipe']]);
    expect(table.rows[0]?.cells[0]?.colSpan).toBe(2);
    expect(table.rows[2]?.cells[0]?.rowSpan).toBe(2);
    expect(table.rows[2]?.cells[0]?.querySelector('strong')?.textContent).toBe('Region');
    expect(table.rows[3]?.cells[0]?.querySelector('br')).not.toBeNull();
  }
});

it('round-trips a merged table as one block between paragraphs, including multiline cell content', () => {
  const editor = open();
  editor.view.pasteHTML(
    '<p>Before</p><table><tr><th colspan="2">Group</th></tr>' +
      '<tr><td><pre>let a = 1\n\nlet b = 2</pre></td><td>Side</td></tr></table><p>After</p>',
    pasteEvent(),
  );
  const restored = open(editor.getMarkdown());
  expect(restored.getJSON()).toEqual(editor.getJSON());
  expect(restored.state.doc.child(1).child(1).child(0).firstChild?.textContent).toBe(
    'let a = 1\n\nlet b = 2',
  );
});

it('continues saving ordinary tables as Markdown with pipes and line breaks', () => {
  const editor = open();
  editor.view.pasteHTML(
    '<table><tr><th>A</th><th>B</th><th>C</th><th>D</th></tr>' +
      '<tr><td>one</td><td>two<br>lines</td><td>a | b</td><td>four</td></tr>' +
      '<tr><td>five</td><td>six</td><td>seven</td><td>eight</td></tr>' +
      '<tr><td>nine</td><td>ten</td><td>eleven</td><td>twelve</td></tr></table>',
    pasteEvent(),
  );
  const markdown = editor.getMarkdown();
  expect(markdown).toContain('| A');
  expect(open(markdown).view.dom.querySelector('table')?.innerHTML).toBe(
    editor.view.dom.querySelector('table')?.innerHTML,
  );
});
