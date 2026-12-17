import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { basename, dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';

const script = fileURLToPath(new URL('./migration-counts.mjs', import.meta.url));
const modules = fileURLToPath(new URL('../node_modules/', import.meta.url));

function fixture(t) {
  const root = mkdtempSync(join(modules, '.migration-counts-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  function write(path, source) {
    const file = join(root, 'web', path);
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, source);
  }
  mkdirSync(join(root, 'web/scripts'), { recursive: true });
  const copiedScript = join(root, 'web/scripts/migration-counts.mjs');
  for (const module of [
    script,
    ...['migration-capabilities.mjs', 'migration-capability-sites.mjs'].map((name) =>
      fileURLToPath(new URL(name, import.meta.url)),
    ),
  ])
    copyFileSync(module, join(root, 'web/scripts', basename(module)));
  function run(args = [], revision = '') {
    const result = spawnSync(process.execPath, [copiedScript, ...args], {
      cwd: join(root, 'web'),
      encoding: 'utf8',
      env: { ...process.env, CMA_MIGRATION_COUNTS_BASE: revision },
    });
    if (result.error) throw result.error;
    return result;
  }
  function freeze() {
    const result = run(['--print']);
    assert.equal(result.status, 0, result.stderr);
    write('scripts/migration-counts-baseline.json', result.stdout);
    return JSON.parse(result.stdout).counts;
  }
  function git(...args) {
    return execFileSync('git', args, { cwd: root, encoding: 'utf8' }).trim();
  }
  function commit() {
    git('add', 'web');
    git(
      '-c',
      'core.hooksPath=/dev/null',
      '-c',
      'commit.gpgSign=false',
      '-c',
      'user.name=Fixture',
      '-c',
      'user.email=fixture@example.invalid',
      'commit',
      '-qm',
      'Fixture baseline',
    );
    return git('rev-parse', 'HEAD');
  }
  return { write, run, freeze, git, commit };
}

test('counts all seven patterns by occurrence within production source directories', (t) => {
  const { write, freeze } = fixture(t);
  const source = `
    // button.focus() is in a comment.
    const description = 'new AbortController() and role="status"';
    button.focus(); button?.['focus']?.();
    const [busy, setBusy] = React.useState(false);
    const [pendingAction, setPendingAction] = useState(null);
    const [hidden, setHidden] = useState(false);
    const controller = new AbortController();
    document.addEventListener('visibilitychange', refresh);
    document.removeEventListener('visibilitychange', refresh);
    window.localStorage.setItem('fixture', 'value');
    sessionStorage['fixture'];
    const content = <><div role="status" /><div role={'status'} />
      <div role="tree" /><div role="tablist" /><div role="tooltip" />
      <div role="listbox" /><div role="combobox" /><form /></>;
  `;
  write('src/agent/nested/page.tsx', source);
  write('src/agent/page.test.tsx', source);
  write('src/test/fixture.tsx', source);
  write('src/shell/page.mjs', source);
  write('src/main.ts', 'screen.focus();');
  assert.deepEqual(freeze(), {
    '.': {
      focus: 1,
      statusRole: 0,
      busyState: 0,
      abortController: 0,
      visibilityListener: 0,
      storage: 0,
      widgetRole: 0,
    },
    agent: {
      focus: 2,
      statusRole: 2,
      busyState: 2,
      abortController: 1,
      visibilityListener: 1,
      storage: 2,
      widgetRole: 5,
    },
  });
});

test('a second focus call fails even if the baseline rises or another directory improves', (t) => {
  const { write, run, freeze, git, commit } = fixture(t);
  git('init', '-q');
  write('src/agent/page.ts', 'input.focus();');
  write('src/shell/page.ts', 'link.focus();');
  const introducingBase = commit();
  freeze();
  assert.equal(run([], introducingBase).status, 0, 'initial baseline equals base source counts');
  const baseline = commit();
  assert.equal(run([], baseline).status, 0);

  write('src/agent/page.ts', 'input.focus(); input.focus();');
  const added = run([], baseline);
  assert.equal(added.status, 1);
  assert.match(added.stderr, /agent focus increased from 1 to 2/);
  write('src/shell/page.ts', 'export {};');
  freeze();
  const raised = run([], baseline);
  assert.equal(raised.status, 1);
  assert.match(raised.stderr, /agent focus increased from 1 to 2/);

  write('src/agent/page.ts', 'input.focus();');
  const stale = run([], baseline);
  assert.equal(stale.status, 1);
  assert.match(stale.stderr, /agent focus is 1, baseline records 2/);
  freeze();
  assert.equal(run([], baseline).status, 0);
});

test('charges wrapper spellings to the caller even through a new or moved module', (t) => {
  const { write, run, freeze, git, commit } = fixture(t);
  git('init', '-q');
  write('src/documents/page.ts', 'target.focus(); target.focus(); new AbortController();');
  const base = commit();
  write('src/ui/focus.ts', 'export const focusTarget = (target) => target?.focus();');
  write(
    'src/api-client/cancellation.ts',
    'export function createRequestCancellation() { return new AbortController(); }',
  );
  write(
    'src/ui/exports.ts',
    `export { focusTarget as focus } from './focus';
    export { createRequestCancellation } from '../api-client/cancellation';`,
  );
  write('src/ui/index.ts', "export * from './exports';");
  write(
    'src/documents/cancellation.ts',
    `
    import * as tools from '../ui';
    export const forward = tools.createRequestCancellation;
  `,
  );
  write(
    'src/documents/page.ts',
    `
    import { focus as handoff } from '../ui';
    import * as tools from '../ui';
    import { forward } from './cancellation';
    handoff?.(target); tools['focus'](target); forward();
    function local(handoff, createRequestCancellation) { handoff(target); createRequestCancellation(); }
  `,
  );
  const counts = freeze();
  assert.equal(counts.documents.focus, 2);
  assert.equal(counts.documents.abortController, 1);
  assert.equal(counts.ui.focus, 0);
  assert.equal(counts['api-client'].abortController, 0);
  assert.equal(run([], base).status, 0);

  write('src/ui/focus.ts', "export { handoffFocus as focusTarget } from '../shell/transfer';");
  write('src/shell/transfer.ts', 'export const handoffFocus = (target) => target?.focus();');
  assert.deepEqual(freeze().documents, counts.documents);
  assert.equal(run([], base).status, 0);

  write(
    'src/documents/page.ts',
    "import * as tools from '../ui'; tools.focus(target); tools.focus(target); tools.focus(target); tools.createRequestCancellation();",
  );
  assert.match(run([], base).stderr, /documents focus increased from 2 to 3/);
});

test('rejects wrapper references that cannot be attributed to a static invocation', (t) => {
  const { write, run } = fixture(t);
  write('src/ui/focus.ts', 'export const handoff = (target) => target?.focus();');
  for (const source of [
    "import { handoff } from '../ui/focus'; let dispatch = handoff; dispatch(target);",
    "import { handoff } from '../ui/focus'; const dispatch = { handoff }; dispatch.handoff(target);",
    "import * as tools from '../ui/focus'; tools[key](target);",
    "void import('../ui/focus');",
  ]) {
    write('src/documents/page.ts', source);
    const result = run(['--print']);
    assert.equal(result.status, 1, source);
    assert.match(
      result.stderr,
      /documents\/page\.ts:1 use a direct call or static alias for focus/,
    );
  }
});

test('a repair must remove inherited excess calls and stale caller records', (t) => {
  const { write, run, freeze, git, commit } = fixture(t);
  git('init', '-q');
  const file = 'src/agent/input.ts';
  const manifest = 'scripts/migration-focus-sites.json';
  const caller = {
    path: 'agent/input.ts',
    metric: 'focus',
    anchor: 'handoff ( input )',
    owner: 'caller',
    reason: 'The composer chooses its input.',
  };
  const source = "import { handoff } from '../ui/focus'; handoff(input);";
  write('src/ui/focus.ts', 'export const handoff = (target) => target?.focus();');
  write(file, source);
  write(manifest, JSON.stringify([caller]));
  freeze();

  write(file, source + ' handoff(input);');
  write(manifest, JSON.stringify([caller, { ...caller, path: 'agent/removed.ts' }]));
  const base = commit();
  assert.match(run(['--print', base]).stderr, /exceeds the classified count/);
  assert.match(run([], base).stderr, /exceeds the classified count/);

  write(manifest, JSON.stringify([{ ...caller, count: 2 }]));
  freeze();
  assert.match(run([], base).stderr, /agent focus increased from 1 to 2/);

  write(file, source);
  write(manifest, JSON.stringify([caller, { ...caller, path: 'agent/removed.ts' }]));
  assert.match(run([], base).stderr, /Stale capability site at agent\/removed.ts/);
  write(manifest, JSON.stringify([caller]));
  freeze();
  const repaired = run([], base);
  assert.equal(repaired.status, 0, repaired.stderr);
});

test('keeps wrapper owner credit specific and fails stale or deleted contracts', (t) => {
  const { write, run, freeze, git, commit } = fixture(t);
  git('init', '-q');
  const manifest = 'scripts/migration-cancellation-sites.json';
  const command = 'src/data/command.ts';
  const source = `import { createRequestCancellation } from '../api-client/cancellation';
    export function request() {
      const request = createRequestCancellation();
      return { signal: request.signal, cancel: () => request.abort() };
    }`;
  write(
    'src/api-client/cancellation.ts',
    'export const createRequestCancellation = () => new AbortController();',
  );
  write(command, source);
  write('src/data/command.test.ts', 'export {};');
  write(
    manifest,
    JSON.stringify([
      {
        path: 'data/command.ts',
        metric: 'abortController',
        anchor: 'createRequestCancellation ( )',
        owner: 'infrastructure',
        reason: 'Owns the independent request signal and cancellation.',
        tests: ['data/command.test.ts'],
      },
    ]),
  );
  assert.equal(freeze().data.abortController, 0);
  const base = commit();
  assert.equal(run([], base).status, 0);

  git('rm', `web/${manifest}`);
  assert.match(run([], base).stderr, /Keep each capability sites manifest/);
  write(manifest, '[]');
  assert.match(run([], base).stderr, /data abortController increased from 0 to 1/);

  write(manifest, git('show', `${base}:web/${manifest}`));
  write(command, 'export {};');
  assert.match(run([], base).stderr, /Stale capability site at data\/command\.ts/);
  write(manifest, '[]');
  assert.equal(run([], base).status, 0);
});

test('measures owning-layer operations by file and keeps baseline equality and ceilings', (t) => {
  const { write, run, freeze, git, commit } = fixture(t);
  git('init', '-q');
  write('src/ui/consumer.ts', 'button.focus();');

  const contract = {
    'ui/focus.ts': {
      reason: 'The shared focus primitive makes the browser handoff.',
      counts: { focus: 1 },
    },
  };
  write('scripts/migration-counts-owner-sites.json', JSON.stringify(contract));
  write('src/ui/focus.ts', 'target.focus();');
  freeze();
  const baseline = commit();
  assert.equal(run([], baseline).status, 0, 'the named owner operation has an exact count');

  write('src/ui/focus.ts', 'target.focus(); fallback.focus();');
  const extraOwnerSite = run([], baseline);
  assert.equal(extraOwnerSite.status, 1);
  assert.match(extraOwnerSite.stderr, /ui\/focus\.ts focus is 2, owner contract records 1/);

  contract['ui/focus.ts'].counts.focus = 2;
  write('scripts/migration-counts-owner-sites.json', JSON.stringify(contract));
  const raisedAllowance = run([], baseline);
  assert.equal(raisedAllowance.status, 1);
  assert.match(raisedAllowance.stderr, /ui\/focus\.ts focus owner allowance increased from 1 to 2/);

  contract['ui/focus.ts'].counts.focus = 1;
  contract['ui/added.ts'] = {
    reason: 'Another focus implementation.',
    counts: { focus: 1 },
  };
  write('src/ui/added.ts', 'target.focus();');
  write('scripts/migration-counts-owner-sites.json', JSON.stringify(contract));
  write('src/ui/focus.ts', 'target.focus();');
  const expandedScope = run([], baseline);
  assert.equal(expandedScope.status, 1);
  assert.match(expandedScope.stderr, /ui\/added\.ts focus owner allowance increased from 0 to 1/);

  delete contract['ui/added.ts'];
  write('src/ui/added.ts', 'export {};');
  write('scripts/migration-counts-owner-sites.json', JSON.stringify(contract));
  write('src/ui/focus.ts', 'target.focus();');
  write('src/ui/consumer.ts', 'button.focus(); other.focus();');
  freeze();
  const addedConsumerSite = run([], baseline);
  assert.equal(addedConsumerSite.status, 1);
  assert.match(addedConsumerSite.stderr, /ui focus increased from 1 to 2/);

  write('src/ui/consumer.ts', 'export {};');
  const stale = run([], baseline);
  assert.equal(stale.status, 1);
  assert.match(stale.stderr, /ui focus is 0, baseline records 2/);
  freeze();
  assert.equal(run([], baseline).status, 0);
  const current = commit();
  assert.deepEqual(JSON.parse(run(['--print', current]).stdout).counts, freeze());

  write('src/ui/focus.ts', 'export {};');
  write('scripts/migration-counts-owner-sites.json', '{}');
  assert.equal(run([], current).status, 0, 'a removed owner operation lowers its allowance');
});

test('uses the original semantic owner ceilings when the base predates the manifest', (t) => {
  const { write, run, freeze, git, commit } = fixture(t);
  git('init', '-q');
  write('src/ui/consumer.ts', 'export {};');
  freeze();
  const baseline = commit();
  const contract = {
    'ui/MenuRow.tsx': {
      reason: 'The menu row hands focus to its active control.',
      counts: { focus: 1 },
    },
  };
  write('scripts/migration-counts-owner-sites.json', JSON.stringify(contract));
  write('src/ui/MenuRow.tsx', 'const button = document.body; button.focus();');
  assert.equal(run([], baseline).status, 0);

  contract['ui/MenuRow.tsx'].counts.focus = 2;
  write('scripts/migration-counts-owner-sites.json', JSON.stringify(contract));
  write('src/ui/MenuRow.tsx', 'const button = document.body; button.focus(); button.focus();');
  const raisedAllowance = run([], baseline);
  assert.equal(raisedAllowance.status, 1);
  assert.match(
    raisedAllowance.stderr,
    /ui\/MenuRow\.tsx focus owner allowance increased from 1 to 2/,
  );
});

test('keeps a retired owner allowance frozen at zero', (t) => {
  const { write, run, freeze, git, commit } = fixture(t);
  git('init', '-q');
  const manifest = 'scripts/migration-counts-owner-sites.json';
  const source = 'src/ui/MenuRow.tsx';
  const contract = JSON.stringify({
    'ui/MenuRow.tsx': {
      reason: 'The menu row hands focus to its active control.',
      counts: { focus: 1 },
    },
  });
  write(manifest, contract);
  write(source, 'const button = document.body; button.focus();');
  freeze();
  const base = commit();

  git('rm', `web/${manifest}`);
  write(source, 'export {};');
  const deletedManifest = run([], base);
  assert.equal(deletedManifest.status, 1, 'deleting the manifest would reset the frozen ceiling');
  assert.match(deletedManifest.stderr, /Keep the owner sites manifest/);

  write(manifest, '{}');
  assert.equal(run([], base).status, 0, 'an empty manifest records all retired allowances');
  const retired = commit();
  write(source, 'const button = document.body; button.focus();');
  write(manifest, contract);
  const restoredAllowance = run([], retired);
  assert.equal(restoredAllowance.status, 1);
  assert.match(restoredAllowance.stderr, /focus owner allowance increased from 0 to 1/);
});
