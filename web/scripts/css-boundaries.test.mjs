import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';

const scripts = fileURLToPath(new URL('./', import.meta.url));
const modules = fileURLToPath(new URL('../node_modules/', import.meta.url));

function fixture(t) {
  const root = mkdtempSync(join(modules, '.css-boundaries-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const web = join(root, 'web');
  const cli = join(web, 'scripts/css-boundaries.mjs');
  mkdirSync(dirname(cli), { recursive: true });
  copyFileSync(join(scripts, 'css-boundaries.mjs'), cli);
  function git(...args) {
    return execFileSync('git', args, { cwd: root, encoding: 'utf8' }).trim();
  }
  function write(path, text) {
    const file = join(web, 'src', path);
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, text);
  }
  function commit() {
    git('add', 'web/src');
    git(
      '-c',
      'core.hooksPath=/dev/null',
      '-c',
      'commit.gpgSign=false',
      '-c',
      'user.name=CSS boundary fixture',
      '-c',
      'user.email=fixture@example.invalid',
      'commit',
      '-qm',
      'CSS fixture',
    );
    return git('rev-parse', 'HEAD');
  }
  function check(...args) {
    const result = spawnSync(process.execPath, [cli, ...args], { cwd: root, encoding: 'utf8' });
    if (result.error) throw result.error;
    return result;
  }
  git('init', '-q');
  write('keep.ts', 'export {};');
  return { web, write, commit, check };
}

test('ratchets the tracked global count and enforces the approved ceiling', (t) => {
  const { web, write, commit, check } = fixture(t);
  for (let index = 1; index <= 136; index += 1) write('nested/' + index + '.css', '');
  const base136 = commit();
  assert.equal(check(base136).status, 0);
  write('nested/extra.css', '');
  assert.match(check(base136).stderr, /global-css-count \(137 files, base 136, ceiling 136\)/);
  const base137 = commit();
  assert.match(check(base137).stderr, /global-css-count \(137 files, base 137, ceiling 136\)/);
  rmSync(join(web, 'src/nested/extra.css'));
  rmSync(join(web, 'src/nested/136.css'));
  assert.equal(check(base136).status, 0);
  const base135 = commit();
  write('nested/untracked.css', '');
  const increase = check(base135);
  assert.equal(increase.status, 1);
  assert.match(increase.stderr, /global-css-count \(136 files, base 135, ceiling 136\)/);
});

test('lets the module count fall but never rise', (t) => {
  const { web, write, commit, check } = fixture(t);
  write('ui/one.module.css', '');
  write('ui/two.module.css', '');
  const base = commit();
  assert.equal(check(base).status, 0);
  write('ui/three.module.css', '');
  const increase = check(base);
  assert.equal(increase.status, 1);
  assert.match(increase.stderr, /module-css-count \(3 files, base 2\)/);
  rmSync(join(web, 'src/ui/two.module.css'));
  assert.equal(check(base).status, 0);
  rmSync(join(web, 'src/ui/one.module.css'));
  const lower = commit();
  assert.match(check(lower).stdout, /1 modules \(base 1\)/);
  write('ui/one.module.css', '');
  assert.match(check(lower).stderr, /module-css-count \(2 files, base 1\)/);
});

test('a global sheet cannot be renamed into a module', (t) => {
  const { web, write, commit, check } = fixture(t);
  write('page.css', '');
  const base = commit();
  rmSync(join(web, 'src/page.css'));
  write('page.module.css', '');
  assert.match(check(base).stderr, /module-css-count \(1 files, base 0\)/);
});

test('allows local and same-directory module composition, comments and valid colors', (t) => {
  const { write, commit, check } = fixture(t);
  write('ui/peer.module.css', '.peer { color: var(--dsw-alias-label-primary); }');
  write(
    'ui/widget.module.css',
    [
      '/* :global(.x), [class~=x], outline: var(--dsw-alias-label-dimmed) */',
      '.local { border: 1px solid var(--dsw-alias-border-l2); }',
      '.widget { composes: local; content: ":global(.x) [class~=x]"; }',
      '.external { composes: peer from "./peer.module.css"; outline-color: var(--dsw-alias-brand-primary); }',
      '.widget[data-description=":global(.x) [class~=x]"] { color: inherit; }',
      String.raw`/* [cl\61ss~=foreign] b\6frder: var(--dsw-alias-l\61 bel-primary); :import("ignored") */`,
      String.raw`.widget[data-description="[cl\61ss~=foreign] :import(ignored)"] { content: ":export(x)"; }`,
      String.raw`.widget { border-color: var(--dsw-alias-border-l2 /* --dsw-alias-l\61 bel-primary */); }`,
    ].join('\n'),
  );
  const base = commit();
  const result = check(base);
  assert.equal(result.status, 0, result.stderr);
});

test('reports module escapes, cross-directory composition and label tokens with locations', (t) => {
  const { write, commit, check } = fixture(t);
  write('global.css', '.shared { color: inherit; }');
  write('ui/widget.module.css', '');
  const base = commit();
  write(
    'ui/widget.module.css',
    [
      '.one :global(.foreign) { color: inherit; }',
      ':global .foreign { color: inherit; }',
      '.two[class /* label */ ~= "foreign"] { color: inherit; }',
      '.three { composes: item from "../other/../nested/base.module.css"; }',
      '.four { composes: item from "package/other.module.css"; }',
      '.five { composes: item from "/shared/other.module.css"; }',
      '.six { composes: item from global; }',
      '.seven { compose-with: global(item); }',
      '.eight { outline: 2px solid var(--focus, var(--dsw-alias-label-primary)); }',
      '.nine { border-block-end-color: var(--dsw-alias-label-secondary); }',
      '.ten { composes: foreign from "../other/foreign.module.css", peer from "./peer.module.css"; }',
    ].join('\n'),
  );
  write('global.css', '.shared { border-left: 1px solid var(--dsw-alias-label-dimmed); }');
  const result = check(base);
  assert.equal(result.status, 1);
  const diagnostics = result.stderr.trim().split('\n');
  assert.deepEqual(diagnostics, [
    'web/src/global.css:1: border-outline-label-token',
    'web/src/ui/widget.module.css:1: module-global-selector',
    'web/src/ui/widget.module.css:2: module-global-selector',
    'web/src/ui/widget.module.css:3: module-class-attribute',
    ...[4, 5, 6, 7, 8, 11].map(
      (line) => 'web/src/ui/widget.module.css:' + line + ': module-compose-directory',
    ),
    'web/src/ui/widget.module.css:9: border-outline-label-token',
    'web/src/ui/widget.module.css:10: border-outline-label-token',
  ]);
});

test('rejects identifier escapes in module attributes and border or outline rules', (t) => {
  const { write, commit, check } = fixture(t);
  write('global.css', '.sample { color: inherit; }');
  write('ui/escaped.module.css', '');
  const base = commit();
  write(
    'ui/escaped.module.css',
    [
      String.raw`.sample[cl\61ss~="foreign"] { color: inherit; }`,
      String.raw`.sample[svg|cl\61 ss ~= "foreign"] { color: inherit; }`,
      String.raw`.sample { b\6frder: 1px solid var(--dsw-alias-label-primary); }`,
      String.raw`.sample { outl\69 ne-color: var(--dsw-alias-label-primary); }`,
      String.raw`.sample { border: 1px solid var(--dsw-alias-l\61 bel-primary); }`,
      String.raw`.sample { outline: 2px solid var(--fallback, var(--dsw-alias-\6c abel-primary)); }`,
      String.raw`.sample { border-color: v\61r(\2d\2d dsw-alias-label-primary); }`,
      String.raw`.sample\\[cl\61ss~="foreign"] { color: inherit; }`,
    ].join('\n'),
  );
  write('global.css', String.raw`.sample { \62 order-color: var(--dsw-alias-label-primary); }`);
  const result = check(base);
  assert.equal(result.status, 1);
  assert.deepEqual(result.stderr.trim().split('\n'), [
    'web/src/global.css:1: declaration-property-escape',
    'web/src/ui/escaped.module.css:1: module-attribute-name-escape',
    'web/src/ui/escaped.module.css:2: module-attribute-name-escape',
    'web/src/ui/escaped.module.css:8: module-attribute-name-escape',
    'web/src/ui/escaped.module.css:3: declaration-property-escape',
    'web/src/ui/escaped.module.css:4: declaration-property-escape',
    'web/src/ui/escaped.module.css:5: border-outline-value-escape',
    'web/src/ui/escaped.module.css:6: border-outline-value-escape',
    'web/src/ui/escaped.module.css:7: border-outline-value-escape',
  ]);
});

test('rejects ICSS import and export rules in modules', (t) => {
  const { write, commit, check } = fixture(t);
  write('other/peer.module.css', '.peer { color: blue; }');
  write('ui/widget.module.css', '');
  const base = commit();
  write(
    'ui/widget.module.css',
    [
      ':import("../other/peer.module.css") { imported: peer; }',
      '.widget { composes: imported; }',
      ':export { item: widget; }',
      ':export(item) { item: widget; }',
    ].join('\n'),
  );
  const result = check(base);
  assert.equal(result.status, 1);
  assert.deepEqual(result.stderr.trim().split('\n'), [
    'web/src/ui/widget.module.css:1: module-icss',
    'web/src/ui/widget.module.css:3: module-icss',
    'web/src/ui/widget.module.css:4: module-icss',
  ]);
});

test('fails closed on a missing or invalid base and a stylesheet parse error', (t) => {
  const { write, commit, check } = fixture(t);
  const base = commit();
  const missing = check();
  assert.equal(missing.status, 1);
  assert.match(missing.stderr, /comparison-base/);
  const invalid = check('unknown-revision');
  assert.equal(invalid.status, 1);
  assert.match(invalid.stderr, /rev-parse/);
  write('ui/broken.module.css', '.button {');
  const malformed = check(base);
  assert.equal(malformed.status, 1);
  assert.match(malformed.stderr, /web\/src\/ui\/broken\.module\.css:1:1: Unclosed block/);
});
