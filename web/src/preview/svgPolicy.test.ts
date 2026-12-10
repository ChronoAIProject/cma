import { expect, it } from 'vitest';
import { sanitizePreview } from './svgPolicy';
import { validSvgValue } from './svgValues';

it.each([
  ['clean HTML', '<p>Preview text</p>', false],
  ['clean SVG', '<svg><circle r="5"/></svg>', false],
  ['a source lookalike of the sentinel', '<remove></remove><p>Preview text</p>', true],
  ['a removed attribute', '<p title="Preview" hidden>Preview text</p>', true],
  ['an unresolved SVG reference', '<svg><circle r="5" fill="url(#missing)"/></svg>', true],
] as const)('reports source filtering for %s', (_name, source, removed) => {
  expect(sanitizePreview(source, ['html', 'head', 'body', 'p'], ['title']).removed).toBe(removed);
});

const sanitizeChart = (source: string) =>
  sanitizePreview(source, ['html', 'head', 'body'], ['role']);

it.each(['img', 'presentation', 'none'])('preserves the SVG role %s and its text', (role) => {
  const { fragment, removed } = sanitizeChart(
    `<svg role=" ${role} "><title>Revenue</title><desc>Quarterly revenue</desc><circle r="5"/></svg>`,
  );
  expect(removed).toBe(false);
  expect(fragment.querySelector('svg')?.getAttribute('role')).toBe(role);
  expect(fragment.querySelector('title')?.textContent).toBe('Revenue');
  expect(fragment.querySelector('desc')?.textContent).toBe('Quarterly revenue');
  expect(fragment.querySelector('circle')?.getAttribute('r')).toBe('5');
});

it('validates exact role values after DOMPurify trims surrounding whitespace', () => {
  expect(validSvgValue('role', 'img\n')).toBe(false);
  expect(
    sanitizeChart('<svg role="img\n"></svg>').fragment.querySelector('svg')?.getAttribute('role'),
  ).toBe('img');
});

it.each([
  'button',
  'link',
  'dialog',
  'application',
  'alert',
  'unknown',
  '',
  'IMG',
  'Img',
  'img button',
  'none presentation',
  'img\u0001',
  'img\nnone',
  'x'.repeat(4097),
  'javascript:example',
  'data:example',
  'https://example.test',
  'url(#paint)',
  'img&quot; onload=&quot;example',
])('rejects roles outside the SVG enum (%#)', (role) => {
  expect(validSvgValue('role', role)).toBe(false);
  const { fragment, removed } = sanitizeChart(`<svg role="${role}"><circle r="5"/></svg>`);
  expect(removed).toBe(true);
  expect(fragment.querySelector('svg')?.getAttributeNames()).toEqual([]);
  expect(fragment.querySelector('circle')?.getAttribute('r')).toBe('5');
});

it('keeps the role scoped to SVG while stripping separate handlers and resource attributes', () => {
  const { fragment, removed } = sanitizeChart(
    `<svg role="img" xml:role="img" xlink:role="img" onload="example"
      href="https://example.test" aria-label="Revenue" focusable="true" tabindex="0">
      <title role="img">Revenue</title><desc role="none">Quarterly revenue</desc>
      <g role="presentation"><circle r="5" role="img" onclick="example"/></g>
    </svg>`,
  );
  expect(removed).toBe(true);
  expect([...fragment.querySelector('svg')!.attributes].map(({ name }) => name)).toEqual(['role']);
  expect(fragment.querySelectorAll('[role]')).toHaveLength(1);
  expect(fragment.querySelector('desc')?.textContent).toBe('Quarterly revenue');
  expect(fragment.querySelector('circle')?.getAttribute('onclick')).toBeNull();
});
