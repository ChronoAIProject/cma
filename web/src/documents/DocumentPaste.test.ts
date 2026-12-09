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

function reopenAfterRepeatedSaves(editor: Editor) {
  const markdown = editor.getMarkdown();
  const first = open(markdown);
  expect(first.getJSON()).toEqual(editor.getJSON());
  expect(first.getMarkdown()).toBe(markdown);
  const second = open(first.getMarkdown());
  expect(second.getJSON()).toEqual(editor.getJSON());
  expect(second.getMarkdown()).toBe(markdown);
  return second;
}

afterEach(() => editors.splice(0).forEach((editor) => editor.destroy()));

it.each([
  [0, ['First', 'Next']],
  [0, ['First', 'Next', 'Last']],
  [7, ['First', 'Next']],
] as const)('keeps a pasted list starting at %i after saving', (start, items) => {
  const editor = open();
  const entries = items.map((item) => `<li>${item}</li>`).join('');
  editor.view.pasteHTML(`<ol start="${start}">${entries}</ol>`, pasteEvent());
  for (const instance of [editor, reopenAfterRepeatedSaves(editor)]) {
    const list = instance.view.dom.querySelector('ol');
    expect(list?.start).toBe(start);
    expect(Array.from(list?.children ?? [], (item) => item.textContent)).toEqual(items);
  }
});

it('retains a zero-start list inside another list', () => {
  const editor = open();
  editor.view.pasteHTML(
    '<ul><li>Outer<ol start="0"><li>Inner</li></ol></li></ul><p>After</p>',
    pasteEvent(),
  );
  const reopened = reopenAfterRepeatedSaves(editor);
  expect(reopened.view.dom.querySelector('ul ol')?.getAttribute('start')).toBe('0');
});

it.each(['const value = `delta`', 'quote `one` and \\`two\\`', '``one``'])(
  'preserves literal inline-code content through rich paste and reload (%s)',
  (text) => {
    const editor = open();
    editor.view.pasteHTML('<p>Second <code>' + text + '</code> end.</p>', pasteEvent());
    expect(editor.view.dom.querySelector('code')?.textContent).toBe(text);
    expect(reopenAfterRepeatedSaves(editor).view.dom.querySelector('code')?.textContent).toBe(text);
  },
);

it.each(['\n', '\r\n', '\r'])('keeps every paragraph break in pasted text (%j)', (newline) => {
  const editor = open();
  editor.view.pasteText(['first', '', '', 'last', 'end'].join(newline), pasteEvent());
  for (const instance of [editor, reopenAfterRepeatedSaves(editor)]) {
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
  for (const instance of [editor, reopenAfterRepeatedSaves(editor)]) {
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
  const restored = reopenAfterRepeatedSaves(editor);
  expect(restored.state.doc.child(1).child(1).child(0).firstChild?.textContent).toBe(
    'let a = 1\n\nlet b = 2',
  );
});

it('serializes merged cells through the document schema and preserves literal markup as text', () => {
  const editor = open();
  editor.view.pasteHTML(
    '<table><tr><th colspan="2" data-clipboard-only="fixture">Group</th></tr>' +
      '<tr><td><strong>Kept</strong> &lt;em&gt;literal&lt;/em&gt;</td><td>Side</td></tr></table>',
    pasteEvent(),
  );
  const markdown = editor.getMarkdown();
  expect(markdown).toContain('colspan="2"');
  expect(markdown).toContain('&lt;em&gt;literal&lt;/em&gt;');
  expect(markdown).not.toContain('data-clipboard-only');
  const table = reopenAfterRepeatedSaves(editor).view.dom.querySelector('table')!;
  expect(table.querySelector('strong')?.textContent).toBe('Kept');
  expect(table.querySelector('em')).toBeNull();
  expect(table.rows[1]?.cells[0]?.textContent).toBe('Kept <em>literal</em>');
});

it.each([
  [520, 180],
  [200, 500],
])('reopens a pasted table with column widths %i/%i', (left, right) => {
  const editor = open();
  editor.view.pasteHTML(
    `<table><colgroup><col width="${left}"><col width="${right}"></colgroup>` +
      '<tr><th>A</th><th>B</th></tr><tr><td>Left</td><td>Right</td></tr></table>',
    pasteEvent(),
  );
  const widths = (instance: Editor) =>
    Array.from(instance.view.dom.querySelectorAll('col'), (col) => col.style.width);
  expect(widths(editor)).toEqual([`${left}px`, `${right}px`]);
  expect(widths(reopenAfterRepeatedSaves(editor))).toEqual(widths(editor));
});

it('reopens headings alongside paragraphs and alone in ordinary cells', () => {
  const editor = open();
  editor.view.pasteHTML(
    '<table><tr><th>A</th><th>B</th></tr>' +
      '<tr><td><p>Body</p><h2>Section</h2></td><td><h3>Subsection</h3></td></tr></table>',
    pasteEvent(),
  );
  for (const instance of [editor, reopenAfterRepeatedSaves(editor)]) {
    const cells = instance.view.dom.querySelectorAll('td');
    expect(cells[0]?.querySelector('p + h2')?.textContent).toBe('Section');
    expect(cells[1]?.querySelector('h3:only-child')?.textContent).toBe('Subsection');
  }
});

it('continues saving ordinary tables with pipes and line breaks', () => {
  const editor = open();
  editor.view.pasteHTML(
    '<table><tr><th>A</th><th>B</th><th>C</th><th>D</th></tr>' +
      '<tr><td>one</td><td>two<br>lines</td><td>a | b</td><td>four</td></tr>' +
      '<tr><td>five</td><td>six</td><td>seven</td><td>eight</td></tr>' +
      '<tr><td>nine</td><td>ten</td><td>eleven</td><td>twelve</td></tr></table>',
    pasteEvent(),
  );
  expect(reopenAfterRepeatedSaves(editor).view.dom.querySelector('table')?.innerHTML).toBe(
    editor.view.dom.querySelector('table')?.innerHTML,
  );
});

it('reopens legacy pipe tables and retains their inline formatting when saved again', () => {
  const editor = open('| A | B |\n| --- | --- |\n| **Left** | Right |');
  for (const instance of [editor, reopenAfterRepeatedSaves(editor)]) {
    expect(instance.view.dom.querySelector('th')?.textContent).toBe('A');
    expect(instance.view.dom.querySelector('td strong')?.textContent).toBe('Left');
  }
});
