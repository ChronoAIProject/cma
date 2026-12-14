import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';

const script = fileURLToPath(new URL('./css-collisions.mjs', import.meta.url));
const shared = '.button, .pill, .input { color: inherit; }';

function fixture(t) {
  const cwd = mkdtempSync(join(tmpdir(), 'css-collisions-'));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  const src = join(cwd, 'src');
  mkdirSync(src);
  function write(file, content) {
    writeFileSync(join(src, file), content);
  }
  write('base.css', shared);
  write('consumer.css', shared);
  function scan() {
    const result = spawnSync(process.execPath, [script], { cwd, encoding: 'utf8' });
    if (result.error) throw result.error;
    return result;
  }
  return { write, scan };
}

test('ignores the same local name in two CSS Modules', (t) => {
  const { write, scan } = fixture(t);
  write('first.module.css', '.control { color: inherit; }');
  write('second.module.css', '.control { color: inherit; }');
  assert.equal(scan().status, 0);
});

test('reports unapproved global collisions and stale exceptions', (t) => {
  const { write, scan } = fixture(t);
  write('consumer.css', '.button, .pill, .control { color: inherit; }');
  write('other.css', '.control { color: inherit; }');
  const result = scan();
  assert.equal(result.status, 1);
  assert.match(result.stderr, /\.control is declared in .*consumer\.css and .*other\.css/);
  assert.match(result.stderr, /\.input is allowed to be shared but no longer is/);
});
