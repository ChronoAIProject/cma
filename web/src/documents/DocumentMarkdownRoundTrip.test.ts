import { Editor, type JSONContent } from '@tiptap/core';
import { afterEach, expect, it } from 'vitest';
import { documentExtensions } from './DocumentExtensions';

const gif = 'data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7';
const editors: Editor[] = [];

afterEach(() => editors.splice(0).forEach((editor) => editor.destroy()));

function create(content: string | JSONContent = '') {
  const editor = new Editor({
    extensions: documentExtensions(),
    content,
    ...(typeof content === 'string' ? { contentType: 'markdown' as const } : {}),
  });
  editors.push(editor);
  return editor;
}

function expectStableSave(editor: Editor) {
  const expected = editor.getJSON();
  const markdown = editor.getMarkdown();
  const reopened = create(markdown);
  expect(reopened.getJSON()).toEqual(expected);
  expect(reopened.getMarkdown()).toBe(markdown);
  expect(create(reopened.getMarkdown()).getJSON()).toEqual(expected);
}

it.each([0, 1])('keeps consecutive manual breaks inside ordered list item %i', (index) => {
  const br = { type: 'hardBreak' };
  const items = [
    [{ type: 'text', text: 'alpha' }, br, { type: 'text', text: 'beta' }],
    [{ type: 'text', text: 'gamma' }],
  ];
  items[index]!.push(br, br, { type: 'text', text: 'continuation' });
  const editor = create({
    type: 'doc',
    content: [
      {
        type: 'orderedList',
        content: items.map((content) => ({
          type: 'listItem',
          content: [{ type: 'paragraph', content }],
        })),
      },
    ],
  });
  expect(editor.view.dom.querySelectorAll('ol > li')).toHaveLength(2);
  expectStableSave(editor);
});

it.each([
  ['Tag<strong>(test)</strong>Value', 'strong', '(test)'],
  ['Label<em>(beta)</em>End', 'em', '(beta)'],
  ['Pre<strong>name</strong>Post', 'strong', 'name'],
  ['Tag<strong>(two <em>words</em>)</strong>Value', 'strong', '(two words)'],
])('preserves the emphasis and literal text in %s', (html, tag, text) => {
  const editor = create();
  editor.view.pasteHTML('<p>' + html + '</p>', new Event('paste') as ClipboardEvent);
  expect(editor.view.dom.querySelector(tag)?.textContent).toBe(text);
  expectStableSave(editor);
});

it('preserves parenthesized emphasis and a single manual break inside an ordered item', () => {
  const editor = create('3. Tag<strong>(test)</strong>Value  \n   Next\n4. Last');
  expect(editor.view.dom.querySelector('ol')?.start).toBe(3);
  expect(editor.view.dom.querySelector('li strong')?.textContent).toBe('(test)');
  expect(editor.view.dom.querySelector('li br')).not.toBeNull();
  expectStableSave(editor);
});

it('preserves four leading spaces in a paragraph alongside real code', () => {
  const editor = create();
  editor.view.pasteText(
    'Before\n    Approved for review\nAfter',
    new Event('paste') as ClipboardEvent,
  );
  const blocks = editor.getJSON().content!;
  editor.commands.setContent({
    type: 'doc',
    content: [...blocks, { type: 'codeBlock', content: [{ type: 'text', text: '    code' }] }],
  });
  expect(editor.view.dom.querySelectorAll('p')[1]?.textContent).toBe('    Approved for review');
  expect(editor.state.doc.child(3).type.name).toBe('codeBlock');
  expect(editor.state.doc.child(3).textContent).toBe('    code');
  expectStableSave(editor);
});

it.each(['Panel B ] result', '结果 ] 说明', '[balanced]', 'A [', '\\] &amp; <detail>'])(
  'preserves a pasted image and the exact alt text %s',
  (alt) => {
    const container = document.createElement('div');
    const image = document.createElement('img');
    image.src = gif;
    image.alt = alt;
    image.title = 'Synthetic image';
    container.append(image);
    const editor = create();
    editor.view.pasteHTML(
      '<p>Before image</p>' + container.innerHTML + '<p>After image</p>',
      new Event('paste') as ClipboardEvent,
    );
    expect(editor.getJSON().content?.map((node) => node.type)).toEqual([
      'paragraph',
      'image',
      'paragraph',
    ]);
    expect(editor.getJSON().content?.[1]?.attrs).toMatchObject({ src: gif, alt });
    expectStableSave(editor);
  },
);

it.each([3, 4, 9])('round-trips a pasted code block with a fence of length %i', (length) => {
  const fence = String.fromCharCode(96);
  const code = ['Heading', fence.repeat(length), '  ' + fence.repeat(3), '~~~', 'sample'].join(
    '\n',
  );
  const editor = create();
  editor.view.pasteHTML(
    '<pre><code class="language-markdown">' + code + '</code></pre><p>Second control paragraph</p>',
    new Event('paste') as ClipboardEvent,
  );
  expect(editor.getJSON().content).toMatchObject([
    { type: 'codeBlock', attrs: { language: 'markdown' }, content: [{ text: code }] },
    { type: 'paragraph', content: [{ text: 'Second control paragraph' }] },
  ]);
  expectStableSave(editor);
});

it.each(['# plain label', '## plain label', '###', '---', '- - -', '===', '> literal quote'])(
  'keeps pasted plain text %s in a paragraph',
  (literal) => {
    const editor = create();
    const lines = ['QA start', literal, 'Final text'];
    editor.view.pasteText(lines.join('\n'), new Event('paste') as ClipboardEvent);
    expect(editor.getJSON().content).toEqual(
      lines.map((text) => ({ type: 'paragraph', content: [{ type: 'text', text }] })),
    );
    expectStableSave(editor);
  },
);
