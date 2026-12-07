import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { expect, it } from 'vitest';
const css = readFileSync(resolve(process.cwd(), 'src/agent/ToolCallRows.css'), 'utf8');
it('uses shared font, line and failure roles on full-size focusable tool rows', () => {
  for (const token of ['workspace-tool-font', 'border-l1', 'state-error-primary'])
    expect(css).toContain(`var(--dsw-alias-${token})`);
  expect(css).toContain('min-height: 40px');
  expect(css).toContain('min-height: 44px');
  expect(css).not.toMatch(/#[a-f0-9]{3,8}\b/i);
  expect(css).toContain(':focus-visible');
  expect(css).toContain('(pointer: coarse)');
});
