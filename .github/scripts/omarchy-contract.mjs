import assert from 'node:assert/strict';
import { mkdirSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { campaign } from './runtime-image-evidence.mjs';

try {
  const [revision, destination] = process.argv.slice(2);
  assert.ok(process.argv.length === 4 && revision && destination);
  const output = resolve(destination);
  mkdirSync(dirname(output), { recursive: true });
  campaign('cma-runtime-omarchy:ci', revision, output, undefined, 'omarchy');
  process.stdout.write('Omarchy runtime image contract and exact cleanup passed\n');
} catch {
  process.stderr.write('Omarchy runtime image evidence is not passing; raw diagnostics withheld\n');
  process.exitCode = 1;
}
