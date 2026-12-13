import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { expect, it } from 'vitest';

const css = readFileSync(resolve(process.cwd(), 'src/agent/MessageContent.css'), 'utf8');

it('underlines reply links at rest, so they never rely on colour alone', () => {
  const link = css.match(/\.agent-content a \{[^}]*\}/)?.[0] ?? '';
  expect(link).toMatch(/text-decoration: underline/);
  expect(link).not.toMatch(/transition: all/);
});
