import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { cpSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';

test('the native replay entry point forwards stdio and native exit status', (t) => {
  const checkout = mkdtempSync(join(tmpdir(), 'cma-native-bridge-'));
  t.after(() => rmSync(checkout, { recursive: true, force: true }));
  const scripts = join(checkout, 'web/scripts');
  const targets = join(checkout, 'api/target/debug');
  mkdirSync(scripts, { recursive: true });
  mkdirSync(targets, { recursive: true });
  const launcher = join(scripts, 'ci-native-replay-bridge.mjs');
  cpSync(new URL('./ci-native-replay-bridge.mjs', import.meta.url), launcher);
  writeFileSync(join(targets, 'cma-codex-acp'), '#!/bin/sh\ncat\nexit 7\n', { mode: 0o700 });

  const result = spawnSync(process.execPath, [launcher], {
    input: '{"id":1}\n',
    encoding: 'utf8',
    timeout: 5000,
  });
  assert.equal(result.error, undefined);
  assert.equal(result.stdout, '{"id":1}\n');
  assert.equal(result.status, 7);
});
