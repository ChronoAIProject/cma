import assert from 'node:assert/strict';
import test from 'node:test';
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { probeModules } from './runtime-image-evidence.mjs';

const entries = {
  'runtime-image-probe.mjs': 'runtime image probe failed at runtime-ready; raw runtime data withheld\n',
  'runtime-bootstrap-probe.mjs': 'runtime bootstrap probe failed at bootstrap-native-initialization; raw runtime data withheld\n',
};
// The image probe loads this one only for the Codex version whose campaign mounts it.
const conditional = ['omarchy-codex-aliases.mjs'];

// Sibling modules a file imports: from './x', import './x' or import('./x').
function imports(name) {
  const source = readFileSync(new URL(name, import.meta.url), 'utf8');
  return [...source.matchAll(/(?:\bfrom|\bimport)\s*\(?\s*['"]\.\/([^'"]+)['"]/g)].map((match) => match[1]);
}

test('probe modules import in one direction and the campaign mounts every one of them', () => {
  const reach = (name, path) => {
    assert.ok(!path.includes(name), `${[...path, name].join(' -> ')} imports a module back`);
    return [name, ...imports(name).flatMap((next) => reach(next, [...path, name]))];
  };
  const reached = new Set(Object.keys(entries).flatMap((entry) => reach(entry, [])));
  assert.deepEqual([...reached].sort(), [...probeModules, ...conditional].sort());
});

test('each probe started as the entry module ends through its own failure line', () => {
  // No runtime, control token or sandbox user exists here, so the first check
  // of each probe fails. A probe whose top-level await never settles ends with
  // Node's status 13 instead and names no stage.
  for (const [name, line] of Object.entries(entries)) {
    const result = spawnSync(process.execPath, [fileURLToPath(new URL(name, import.meta.url))], {
      env: { PATH: process.env.PATH }, encoding: 'utf8', timeout: 20000,
    });
    assert.deepEqual([result.status, result.signal, result.stdout, result.stderr], [1, null, '', line], name);
  }
});
