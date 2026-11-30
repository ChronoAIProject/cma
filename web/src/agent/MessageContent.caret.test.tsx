import { render } from '@testing-library/react';
import { expect, it } from 'vitest';
import { MessageContent } from './MessageContent';

it.each([
  ['Paragraph', 'p'],
  ['## Heading', 'h3'],
  ['- First\n  - **最后一项**', 'li'],
  ['- First\n\n  Last paragraph', 'li > p'],
  ['> **Quoted**', 'blockquote > p'],
  ['```sh\nprintf done\n```', 'pre > code'],
  ['| Step | Result |\n| --- | --- |\n| Test | Pass |', 'td'],
])('places a decorative caret at the end of %s', (content, containerSelector) => {
  const { container, rerender } = render(<MessageContent content={content} streaming />);
  const caret = container.querySelector('[data-streaming-caret]');
  expect(container.querySelectorAll('[data-streaming-caret]')).toHaveLength(1);
  expect(caret?.parentElement?.matches(containerSelector)).toBe(true);
  expect(caret).toHaveAttribute('aria-hidden', 'true');
  expect(caret).toBeEmptyDOMElement();
  const text = container.querySelector('.agent-content')?.textContent;
  rerender(<MessageContent content={content} />);
  expect(container.querySelector('[data-streaming-caret]')).toBeNull();
  expect(container.querySelector('.agent-content')?.textContent).toBe(text);
});

it.each(['', 'Text\n\n![Picture](https://example.test/picture.png)', 'Text\n\n---'])(
  'omits the caret when the tail has no text to attach to (%s)',
  (content) => {
    const { container } = render(<MessageContent content={content} streaming />);
    expect(container.querySelector('[data-streaming-caret]')).toBeNull();
  },
);
