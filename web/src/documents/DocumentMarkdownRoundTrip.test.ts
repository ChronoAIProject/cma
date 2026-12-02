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
