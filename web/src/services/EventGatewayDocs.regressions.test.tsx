import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { expect, it } from 'vitest';
import { parse } from 'postcss';

it('keeps print diagrams inside an A4 page and removes the scrolling grid (#5870)', () => {
  const declarations = new Map<string, Record<string, string>>();
  for (const path of ['services/EventGatewayDocs.css', 'shell/AppFrame.css', 'Console.css']) {
    const css = parse(readFileSync(resolve(process.cwd(), 'src', path), 'utf8'));
    css.walkAtRules('media', (media) => {
      if (media.params !== 'print') return;
      media.walkRules((rule) => {
        for (const selector of rule.selectors) {
          const values = declarations.get(selector) ?? {};
          rule.walkDecls((declaration) => {
            values[declaration.prop] = declaration.value;
          });
          declarations.set(selector, values);
        }
      });
    });
  }
  expect(declarations.get('.gateway-docs__layout')?.display).toBe('block');
  expect(declarations.get('.gateway-docs nav')?.display).toBe('none');
  expect(declarations.get('.gateway-docs__diagram img')).toMatchObject({
    'max-height': '240mm',
    'object-fit': 'contain',
    width: '100%',
  });
  expect(declarations.get('.gateway-docs__diagram')?.['break-inside']).toBe('avoid');
  expect(declarations.get('.gateway-docs article h4')?.['break-after']).toBe('avoid');
  for (const selector of ['html', 'body', '#root', '.service-shell', '.service-shell__body']) {
    expect(declarations.get(`${selector}:has(.gateway-docs)`), selector).toMatchObject({
      height: 'auto',
      overflow: 'visible',
    });
  }
  for (const selector of ['.frame', '.frame__center', '.console__surface']) {
    expect(declarations.get(`${selector}:has([data-print-document])`), selector).toMatchObject({
      display: 'block',
      height: 'auto',
      overflow: 'visible',
    });
  }
  for (const selector of [
    '.frame:has([data-print-document]) > .frame__sidebar',
    '.frame:has([data-print-document]) > .frame__details',
    '.frame__center:has([data-print-document]) > .frame__topbar',
  ]) {
    expect(declarations.get(selector)?.display, selector).toBe('none');
  }
});
