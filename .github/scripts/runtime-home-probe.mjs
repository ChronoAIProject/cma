// Digests and home assertions shared by the image probe and the bootstrap
// probe. This module imports no other probe: either probe may be the entry
// module of its process, and an import back to an entry module that is still
// awaiting at top level never settles.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, readlinkSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

export const sha256 = (bytes) => createHash('sha256').update(bytes).digest('hex');

export function homeSnapshot(root) {
  const entries = [];
  const visit = (relative) => {
    const path = join(root, relative);
    const stat = lstatSync(path);
    const entry = { path: relative, mode: stat.mode };
    if (stat.isDirectory()) {
      entries.push({ ...entry, kind: 'directory' });
      for (const child of readdirSync(path).sort()) visit(join(relative, child));
    } else if (stat.isFile()) entries.push({ ...entry, kind: 'file', sha256: sha256(readFileSync(path)) });
    else if (stat.isSymbolicLink()) entries.push({ ...entry, kind: 'symlink', target: readlinkSync(path) });
    else assert.fail('sandbox home has an unsupported entry');
  };
  visit('');
  return sha256(JSON.stringify(entries));
}

export function assertPublicHomeSeed(source) {
  const pending = [source];
  while (pending.length) {
    const path = pending.pop();
    const stat = lstatSync(path);
    assert.ok(stat.isDirectory() || stat.isFile(), 'public home seed must contain only ordinary entries');
    if (stat.isDirectory()) for (const child of readdirSync(path)) pending.push(join(path, child));
  }
  const skill = join(source, '.codex', 'skills', 'nyxid');
  assert.deepEqual(readFileSync(join(skill, 'POST_INSTALL.md')), readFileSync(join(skill, 'references', 'post-install.md')));
  assert.equal(homeSnapshot(join(skill, 'tools')), homeSnapshot(join(skill, 'scripts')));
}

export function initializeEmptyVolume(onStage, fullHome = false) {
  const volume = mkdtempSync(join(tmpdir(), 'cma-empty-home-'));
  const source = '/usr/share/cma-runtime-home';
  const command = fullHome ? '--initialize-home-tree' : '--initialize-home';
  const marker = fullHome ? '.cma-home-layout-v2' : '.cma-home-layout-v1';
  const seededHome = join(volume, 'home', ...(fullHome ? ['cma'] : []));
  const initialize = () => execFileSync('/usr/local/bin/layer4-runtime', [command, volume], {
    encoding: 'utf8', timeout: 30000, stdio: ['ignore', 'pipe', 'pipe'],
  });
  const before = homeSnapshot('/home/cma');
  const publicHome = homeSnapshot(source);
  try {
    onStage('empty-volume-public-seed');
    assert.equal(lstatSync(source).uid, 0);
    assertPublicHomeSeed(source);
    for (const path of ['.codex/auth.json', '.nyxid/access_token', '.cma/provider/codex/auth.json']) {
      assert.equal(existsSync(join(source, path)), false);
    }
    onStage('empty-volume-first-initialization');
    initialize();
    onStage('empty-volume-owned-layout');
    for (const name of ['home', 'state', 'transfer', marker, ...(fullHome ? ['home/cma', 'home/.codex'] : [])]) {
      const metadata = lstatSync(join(volume, name));
      assert.ok(metadata.isDirectory() && !metadata.isSymbolicLink());
      assert.equal(metadata.uid, 10001);
    }
    onStage('empty-volume-seeded-skills');
    assertPublicHomeSeed(seededHome);
    for (const name of ['nyxid', 'ornn-agent-manual-cli']) {
      const relative = join('.codex', 'skills', name, 'SKILL.md');
      assert.deepEqual(readFileSync(join(seededHome, relative)), readFileSync(join(source, relative)));
    }
    assert.deepEqual(readdirSync(join(volume, 'state')), []);
    assert.deepEqual(readdirSync(join(volume, 'transfer')), []);
    writeFileSync(join(seededHome, 'uncommitted-work'), 'preserve across suspension');
    writeFileSync(join(volume, 'state', 'retained-binding'), 'same identity');
    symlinkSync('uncommitted-work', join(seededHome, 'user-link'));
    if (fullHome) writeFileSync(join(volume, 'home', '.codex', 'retained-session'), 'synthetic codex session');
    writeFileSync(join(volume, 'transfer', 'retained-data'), 'unfinished transfer');
    const retained = homeSnapshot(volume);
    assert.throws(() => execFileSync('/usr/local/bin/layer4-runtime', [
      fullHome ? '--initialize-home' : '--initialize-home-tree', volume,
    ], { timeout: 30000, stdio: ['ignore', 'pipe', 'pipe'] }));
    assert.equal(homeSnapshot(volume), retained);
    onStage('empty-volume-retained-replay');
    initialize();
    onStage('empty-volume-content-preserved');
    assert.equal(homeSnapshot(volume), retained);
    assert.equal(homeSnapshot('/home/cma'), before);
    assert.equal(homeSnapshot(source), publicHome);
    rmSync(join(volume, marker), { recursive: true });
    onStage('empty-volume-uncommitted-layout-refused');
    assert.throws(initialize);
    assert.equal(readFileSync(join(seededHome, 'uncommitted-work'), 'utf8'), 'preserve across suspension');
  } finally { rmSync(volume, { recursive: true, force: true }); }
}
