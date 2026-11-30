import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { codexAliases } from './omarchy-codex-aliases.mjs';

function fixture(t) {
  const agentHome = mkdtempSync(join(tmpdir(), 'cma-alias-fixture-'));
  t.after(() => rmSync(agentHome, { recursive: true, force: true }));
  const executable = join(agentHome, 'codex');
  writeFileSync(executable, `#!${process.execPath}\nprocess.stdin.resume();\n`, { mode: 0o700 });
  return { agentHome, executable, root: join(agentHome, 'tmp', 'arg0-linux') };
}

function makeAliases(directory, target) {
  mkdirSync(directory, { recursive: true });
  for (const name of ['apply_patch', 'applypatch', 'codex-linux-sandbox']) {
    symlinkSync(target, join(directory, name));
  }
}

test('observes a complete replacement after the enumerated helper directory disappears', async t => {
  const { agentHome, executable, root } = fixture(t);
  const stale = join(root, 'codex-arg0-stale');
  makeAliases(stale, executable);
  let reads = 0;
  const onStage = stage => {
    if (stage === 'agent-home-helper-target-read' && ++reads === 1) {
      rmSync(stale, { recursive: true });
      makeAliases(join(root, 'codex-arg0-live'), executable);
    }
  };
  assert.equal(await codexAliases(agentHome, 'codex-cli 0.165.0', onStage, executable), root);
  assert.equal(reads, 2);
});

test('rejects a complete helper layout with the wrong executable target', async t => {
  const { agentHome, executable, root } = fixture(t);
  makeAliases(join(root, 'codex-arg0-live'), join(agentHome, 'wrong-target'));
  let lastStage;
  const onStage = stage => { lastStage = stage; };
  await assert.rejects(codexAliases(agentHome, 'codex-cli 0.165.0', onStage, executable), {
    code: 'ERR_ASSERTION',
  });
  assert.equal(lastStage, 'agent-home-helper-target-mismatch');
});
