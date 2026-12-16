import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { parse } from 'postcss';
import { expect, it } from 'vitest';

const css = parse(
  readFileSync(resolve(process.cwd(), 'src/agent/ToolCallRows.module.css'), 'utf8'),
);

it('uses design tokens in place of literal hex colors', () => {
  css.walkDecls((declaration) => {
    expect(declaration.value, declaration.toString()).not.toMatch(
      /#(?:[\da-f]{8}|[\da-f]{6}|[\da-f]{4}|[\da-f]{3})\b/i,
    );
  });
});

it('keeps tool rows and their buttons at least 44px high for a coarse pointer', () => {
  const touchSizedSelectors = new Set<string>();
  css.walkAtRules('media', (media) => {
    if (!media.params.split(',').some((query) => query.trim() === '(pointer: coarse)')) return;
    media.walkRules((rule) => {
      rule.walkDecls('min-height', (declaration) => {
        const height = /^(\d+(?:\.\d+)?)px$/.exec(declaration.value);
        if (height && Number(height[1]) >= 44) {
          for (const selector of rule.selectors) touchSizedSelectors.add(selector);
        }
      });
    });
  });
  expect([...touchSizedSelectors]).toEqual(
    expect.arrayContaining(['.line', '.screenLine', '.line > button', '.screenLine > button']),
  );
});
