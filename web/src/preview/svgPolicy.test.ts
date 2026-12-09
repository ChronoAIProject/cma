import { expect, it } from 'vitest';
import { sanitizePreview } from './svgPolicy';

it.each([
  ['clean HTML', '<p>Preview text</p>', false],
  ['clean SVG', '<svg><circle r="5"/></svg>', false],
  ['a source lookalike of the sentinel', '<remove></remove><p>Preview text</p>', true],
  ['a removed attribute', '<p title="Preview" hidden>Preview text</p>', true],
  ['an unresolved SVG reference', '<svg><circle r="5" fill="url(#missing)"/></svg>', true],
] as const)('reports source filtering for %s', (_name, source, removed) => {
  expect(sanitizePreview(source, ['html', 'head', 'body', 'p'], ['title']).removed).toBe(removed);
});
