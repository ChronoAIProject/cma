import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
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
  copyFileSync(script, copiedScript);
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
    return JSON.parse(result.stdout);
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

test('measures owning-layer operations by file and keeps baseline equality and ceilings', (t) => {
  const { write, run, freeze, git, commit } = fixture(t);
  git('init', '-q');
  write('src/ui/consumer.ts', 'button.focus();');
  freeze();
  const baseline = commit();

  const contract = {
    'ui/focus.ts': {
      reason: 'The shared focus primitive makes the browser handoff.',
      counts: { focus: 1 },
    },
  };
  write('scripts/migration-counts-owner-sites.json', JSON.stringify(contract));
  write('src/ui/focus.ts', 'target.focus();');
  assert.equal(run([], baseline).status, 0, 'the named owner operation has an exact count');

  write('src/ui/focus.ts', 'target.focus(); fallback.focus();');
  const extraOwnerSite = run([], baseline);
  assert.equal(extraOwnerSite.status, 1);
  assert.match(extraOwnerSite.stderr, /ui\/focus\.ts focus is 2, owner contract records 1/);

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
  assert.deepEqual(JSON.parse(run(['--print', current]).stdout), freeze());
});
