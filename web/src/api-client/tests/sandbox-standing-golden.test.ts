// @vitest-environment node
import { createHash } from 'node:crypto';
import { readdirSync, readFileSync } from 'node:fs';
import { expect, it } from 'vitest';

const directory = new URL('./sandbox-standing-golden/', import.meta.url);

it('keeps the published C4 standing fixtures byte identical', () => {
  const files = readdirSync(directory).filter((name) => name.endsWith('.json'));
  const checksums = files.map((file) => {
    const bytes = readFileSync(new URL(file, directory));
    return `${createHash('sha256').update(bytes).digest('hex')}  ${file}`;
  });
  expect(files).toHaveLength(5);
  expect(checksums.join('\n') + '\n').toBe(readFileSync(new URL('SHA256SUMS', directory), 'utf8'));
});
