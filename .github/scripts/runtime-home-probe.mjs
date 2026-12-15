// Digests and home assertions shared by the image probe and the bootstrap
// probe. This module imports no other probe: either probe may be the entry
// module of its process, and an import back to an entry module that is still
// awaiting at top level never settles.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { lstatSync, readFileSync, readdirSync, readlinkSync } from 'node:fs';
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
