import assert from 'node:assert/strict';
import { createHash, randomBytes } from 'node:crypto';
import { readFileSync, writeFileSync, mkdirSync, mkdtempSync, lstatSync, readdirSync, readlinkSync, rmSync, symlinkSync, existsSync } from 'node:fs';
import { execFileSync, spawnSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { pathToFileURL } from 'node:url';
import { githubProxyProbe } from './runtime-github-probe.mjs';

export const historicalChecks = [
  'installed-artifacts', 'non-root-read-only', 'empty-volume-initialization', 'credential-before-install-refused',
  'install-exact-replay', 'credential-after-install', 'agent-resource-pair-replay', 'github-api-proxy', 'daemon-writer-active',
  'agent-home-helper-aliases', 'agent-shell-inherited-path', 'escaping-helper-refused',
  'checkpoint-writers-held', 'checkpoint-exact-replay', 'wrong-resume-token-refused',
  'mutation-while-held-refused', 'checkpoint-download-digest', 'writer-resumed',
  'checkpoint-local-release', 'retired-hold-refused', 'checkpoint-reimport',
  'whole-home-restore', 'restore-local-release',
];
export const checks = [
  'installed-artifacts', 'non-root-read-only', 'empty-volume-initialization',
  'fenced-bootstrap-replay', 'workspace-replay-retains-files', 'slot-replay-retains-files',
  'slot-prepare-retains-identity', 'slot-restart-retains-conversation',
  'slot-purge-removes-live-paths', 'github-api-proxy',
  'daemon-writer-active', 'agent-home-helper-aliases', 'agent-shell-inherited-path',
  'retained-home-content',
];
export const diagnosticStages = [
  'runtime-ready', ...checks, 'complete',
  'empty-volume-public-seed', 'empty-volume-first-initialization',
  'empty-volume-owned-layout', 'empty-volume-seeded-skills',
  'empty-volume-retained-replay', 'empty-volume-content-preserved',
  'empty-volume-uncommitted-layout-refused',
  'agent-home-helper-process', 'agent-home-helper-layout', 'agent-home-helper-targets',
  'agent-home-helper-target-read', 'agent-home-helper-target-mismatch',
];
export const sha256 = (bytes) => createHash('sha256').update(bytes).digest('hex');

// Repository harnesses call these by name: ps answers lock-owner liveness and
// jq filters GitHub CLI output. Every runtime variant ships both on PATH.
const requiredTools = {
  psVersion: ['ps', /^ps from procps-ng ([0-9]+(?:\.[0-9]+)+)$/],
  jqVersion: ['jq', /^jq-([0-9]+(?:\.[0-9]+)+)$/],
};
export const toolVersionPattern = /^[0-9]+(?:\.[0-9]+)+$/;
// Beyond any real PID: the kernel keeps every PID below 4194304.
const absentPid = '4194304';

// Returns { status, stdout }; a command missing from PATH reports status null.
export function localToolRunner(command, args, input = '') {
  const { status, stdout, error } = spawnSync(command, args, {
    input, encoding: 'utf8', timeout: 10000, stdio: ['pipe', 'pipe', 'pipe'],
  });
  return { status: error ? null : status, stdout: stdout ?? '' };
}

export function runtimeToolVersions(run) {
  const versions = {};
  for (const [field, [command, pattern]] of Object.entries(requiredTools)) {
    const { status, stdout } = run(command, ['--version']);
    assert.equal(status, 0, `${command} is not available on PATH`);
    const version = pattern.exec(stdout.trim())?.[1];
    assert.ok(version, `${command} is not the required implementation`);
    versions[field] = version;
  }
  // Harnesses act on exit status, so prove both the positive and negative answer.
  const live = run('ps', ['-o', 'pid=', '-p', '1']);
  assert.ok(live.status === 0 && live.stdout.trim() === '1', 'ps did not report a live process');
  assert.equal(run('ps', ['-o', 'pid=', '-p', absentPid]).status, 1, 'ps did not return the absent-process status');
  const filtered = run('jq', ['-ce', '.items | map(.n) | add'], '{"items":[{"n":1},{"n":2}]}');
  assert.ok(filtered.status === 0 && filtered.stdout.trim() === '3', 'jq did not filter JSON');
  assert.equal(run('jq', ['-e', '.missing'], '{}').status, 1, 'jq -e did not return the null-result status');
  return versions;
}

export async function waitForWriterProgress(read, { timeoutMs = 5000, intervalMs = 25 } = {}) {
  const deadline = performance.now() + timeoutMs;
  let first;
  while (performance.now() < deadline) {
    let value;
    try { value = read(); }
    catch (error) { if (error.code !== 'ENOENT') throw error; }
    if (typeof value === 'string' && /^[1-9][0-9]*$/.test(value)) {
      const count = BigInt(value);
      if (first !== undefined && count > first) return value;
      first ??= count;
    }
    await delay(intervalMs);
  }
  assert.fail('background writer did not advance before the deadline');
}

function homeSnapshot(root) {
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

function initializeEmptyVolume(onStage, fullHome = false) {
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

export function installedCodexVersion(home, command = execFileSync) {
  const before = homeSnapshot(home);
  const scratch = mkdtempSync(join(tmpdir(), 'cma-codex-version-'));
  try {
    // Even --version creates executable-helper symlinks in CODEX_HOME.
    const version = command('codex', ['--version'], {
      encoding: 'utf8', timeout: 10000, stdio: ['ignore', 'pipe', 'pipe'],
      env: { ...process.env, CODEX_HOME: scratch },
    }).trim();
    assert.equal(homeSnapshot(home), before);
    return version;
  } finally { rmSync(scratch, { recursive: true, force: true }); }
}

export function assertAgentShellPath(agentHome, toolDirectory, command = execFileSync) {
  const executable = process.execPath;
  const inspect = 'console.log(JSON.stringify({home:process.env.HOME,path:process.env.PATH,tool:require("node:child_process").execFileSync("cma-shell-path-fixture",{encoding:"utf8"})}))';
  const shellCommand = `${executable} -e '${inspect}'`;
  for (const path of [`${toolDirectory}:${process.env.PATH}`, `${process.env.PATH}:${toolDirectory}`]) {
    for (const mode of ['-c', '-lc']) {
      const actual = JSON.parse(command('/bin/bash', [mode, shellCommand], {
        encoding: 'utf8', timeout: 10000, stdio: ['ignore', 'pipe', 'pipe'],
        env: { ...process.env, HOME: agentHome, CODEX_HOME: agentHome, PATH: path },
      }));
      assert.deepEqual(actual, { home: agentHome, path, tool: 'cma-shell-path-ok\n' });
    }
  }
  const fallback = '/usr/local/bin:/usr/bin:/bin:/usr/local/games:/usr/games';
  for (const setup of ['PATH=""', 'unset PATH']) {
    const actual = command('/bin/bash', ['--noprofile', '--norc', '-c', `${setup}\n. /etc/profile\n/usr/bin/printf '%s' "$PATH"`], {
      encoding: 'utf8', timeout: 10000, stdio: ['ignore', 'pipe', 'pipe'],
      env: { ...process.env, HOME: agentHome, CODEX_HOME: agentHome },
    });
    assert.equal(actual, fallback);
  }
}

// Serialized U2 keys for the isolated image probe, with origin fences 1–4.
const operation = {
  bootstrap: '31656876fa4b3c47c5a325c013ecec50a5eba0c5f8a1bd46ee525efbdb86ae66',
  workspace: '16b5858c6f5c2aa9bbe0cf04cb966e99394853da6a6e4fd82a543d32bf58389a',
  slotOpen: '35f017c57151b005ef0c5414b196446c2654247b85699d7dccead7f10d9ed5eb',
  slotPurge: '3b8a2198c8a029587542b2162c2c604ef51f54414590489998dbc551c2f5553c',
  github2: '7b3c1417bec9c43e364b7018819ce716c2aeb0ddf5b5db7a3287e172a51328b5',
  github3: '8efd15bfebc644e0bf2307b264c684ffc26ea320c34e796f0acfc7e8440fc40c',
  // DeterministicKeyTree("release-image-probe", "release-image-slot-operation", 3).
  prepare: 'aa3bd7536df40c68089ba192dbe558a68d177b3c3bd41771461ed7f8bf935ea7',
  stop: '3a8deac291cd24bb4d0eedb5eb3bb673621fe405f2a7a2e2ff13a0b374bb0c33',
  restart: 'f6733c934d6213049fbdf30c1306344af45c5cf2e7c73d7140ddd07da906c715',
};

async function workspaceProof(base, token, runtime, requestHttp, responseJson) {
  const envelope = { authority_fence: 2, provenance: { originating_fence: 2, runtime },
    request: { rt_op_id: operation.workspace,
      workspace: { workspace_id: 'release-probe-workspace', name: 'ci-batch',
        source: { type: 'init' }, clone_depth: 1 },
      setup: { commands: ['printf setup >> setup-count'], timeout_s: 30, total_timeout_s: 60,
        output_limit: 4096 } } };
  const issue = async () => {
    const reply = await requestHttp(base + '/runtime/workspaces/initialize', envelope, token);
    assert.equal(reply.status, 200);
    return responseJson(reply, [token]);
  };
  const published = await issue();
  assert.equal(published.authority_fence, envelope.authority_fence);
  assert.equal(published.receipt.rt_op_id, operation.workspace);
  assert.equal(published.receipt.workspace.workspace_id, envelope.request.workspace.workspace_id);
  assert.equal(published.receipt.workspace.path, '/home/cma/ci-batch');
  const dirty = join(published.receipt.workspace.path, 'owner-work.txt');
  writeFileSync(dirty, 'retained work');
  assert.deepEqual(await issue(), published);
  assert.equal(readFileSync(join(published.receipt.workspace.path, 'setup-count'), 'utf8'), 'setup');
  assert.equal(readFileSync(dirty, 'utf8'), 'retained work');
  return published.receipt.workspace;
}

// The slot's program leaves this process in a session of its own after its
// parent exits. Only the slot's custodian can still reach it.
const slotOrphan = '/home/cma/ci-slot-orphan';

function liveProcess(pid) {
  let stat;
  try { stat = readFileSync(`/proc/${pid}/stat`, 'utf8'); }
  catch (error) { if (error.code === 'ENOENT' || error.code === 'ESRCH') return undefined; throw error; }
  const [state, , , session, ...rest] = stat.slice(stat.lastIndexOf(')') + 2).trim().split(' ');
  return 'ZX'.includes(state) ? undefined : { session: Number(session), start: rest[15] };
}

// Stop ends the slot's detached orphan, identified by PID and start time,
// while the installation's detached writer outside every slot keeps running.
function slotStopProof() {
  let orphan;
  return {
    async before() {
      const deadline = performance.now() + 5000;
      while (!orphan) {
        let pid;
        try { pid = Number(readFileSync(slotOrphan, 'utf8')); }
        catch (error) { if (error.code !== 'ENOENT') throw error; }
        const live = Number.isSafeInteger(pid) && pid > 1 ? liveProcess(pid) : undefined;
        if (live) orphan = { pid, ...live };
        else if (performance.now() < deadline) await delay(25);
        else assert.fail('slot orphan did not start');
      }
      assert.equal(orphan.session, orphan.pid);
      // Session containment: no slot cgroup holds the orphan, so only the
      // custodian can end it and the check below is not vacuous.
      assert.equal(readFileSync(`/proc/${orphan.pid}/cgroup`, 'utf8'), readFileSync('/proc/1/cgroup', 'utf8'));
    },
    async after() {
      assert.notEqual(liveProcess(orphan.pid)?.start, orphan.start, 'slot stop left its detached orphan');
      await waitForWriterProgress(() => readFileSync('/home/cma/ci-writer', 'utf8'));
    },
  };
}

export async function qualifySlotControls(issue, provenance, plan, opened, credential, complete, stopProof) {
  const authority_fence = provenance.originating_fence;
  const { resources, conversation_id } = opened;
  const { launch } = plan;
  const slot = resources.agent_id;
  const control = async (t, request, receipt) => {
    assert.deepEqual(await issue('/runtime/control', { t, d: { authority_fence, provenance, request } }),
      { t, d: { authority_fence, receipt: { rt_op_id: request.rt_op_id, ...receipt } } });
  };
  await control('prepare_agent_resources_v4', {
    rt_op_id: operation.prepare, credential, resources: plan.resources, conversation_id, launch,
  }, { resources, conversation_id });
  complete('slot-prepare-retains-identity');
  await stopProof?.before();
  await control('stop_agent', { rt_op_id: operation.stop, slot }, { slot, live_processes: 0 });
  await stopProof?.after();
  await control('restart_agent', { rt_op_id: operation.restart, agent: {
    agent_id: slot, conversation_id, cwd: resources.worktree_path, home: resources.home, launch,
  } }, { reopened: { agent_id: slot, conversation_id } });
  complete('slot-restart-retains-conversation');
}

async function slotProof(base, token, runtime, workspace, credential, requestHttp, responseJson, complete) {
  const slot = 'ci-batch-agent';
  const worktree = { workspace: workspace.name, name: slot };
  const shell = [
    `test -e ${slotOrphan} || setsid -f /bin/sh -c 'echo "$$" > ${slotOrphan}; exec sleep 600' </dev/null >/dev/null 2>&1`,
    'while IFS= read -r request; do',
    '  case "$request" in',
    `    *session/new*) test ! -e .cma-probe-conversation || exit 1`,
    `      printf '%s\\n' smoke-conversation > .cma-probe-conversation; result='{"sessionId":"smoke-conversation"}' ;;`,
    `    *session/load*) session=$(printf '%s\\n' "$request" | jq -er .params.sessionId) || exit 1`,
    `      test "$session" = "$(cat .cma-probe-conversation)" || exit 1; result='{}' ;;`,
    `    *) result='{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}' ;;`,
    '  esac',
    '  id=$(printf "%s\n" "$request" | jq -c .id)',
    `  printf '{"jsonrpc":"2.0","id":%s,"result":%s}\\n' "$id" "$result"`,
    'done',
  ].join('\n');
  const issue = async (path, request) => {
    const response = await requestHttp(base + path, request, token);
    assert.equal(response.status, 200);
    return responseJson(response, [token, credential.value]);
  };
  const origin = { originating_fence: 2, runtime, workspace_id: workspace.workspace_id };
  const open = { authority_fence: 2, provenance: origin, request: {
    rt_op_id: operation.slotOpen, resources: { agent_id: slot, worktree,
      base: workspace.resolved_commit, files: [{ path: 'AGENTS.md', bytes: [...Buffer.from('profile')] }] },
    launch: { program: '/bin/sh', args: ['-c', shell] },
  } };
  const openPath = '/runtime/agents/open-complete';
  const saved = await issue(openPath, open);
  assert.equal(saved.authority_fence, 2);
  assert.equal(saved.receipt.rt_op_id, operation.slotOpen);
  assert.equal(saved.receipt.conversation_id, 'smoke-conversation');
  const resources = saved.receipt.resources;
  assert.equal(resources.agent_id, slot);
  assert.equal(resources.base_commit, workspace.resolved_commit);
  assert.equal(resources.worktree_path, join(workspace.path, '.worktrees', slot));
  assert.equal(resources.home, join('/home/cma/.cma/agents', slot, 'home'));
  assert.ok(lstatSync(resources.worktree_path).isDirectory());
  assert.ok(lstatSync(resources.home).isDirectory());
  const dirty = join(resources.worktree_path, 'owner-work.txt');
  const instructions = join(resources.home, 'AGENTS.md');
  assert.equal(readFileSync(instructions, 'utf8'), 'profile');
  writeFileSync(dirty, 'retained work');
  writeFileSync(instructions, 'owner-edited profile');
  assert.deepEqual(await issue(openPath, { ...open, authority_fence: 3 }),
    { ...saved, authority_fence: 3 });
  const stale = await requestHttp(base + openPath, open, token);
  assert.equal(stale.status, 409);
  assert.deepEqual(await responseJson(stale, [token]), { code: 'stale_fence', current_fence: 3 });
  assert.equal(readFileSync(dirty, 'utf8'), 'retained work');
  assert.equal(readFileSync(instructions, 'utf8'), 'owner-edited profile');
  complete('slot-replay-retains-files');
  await qualifySlotControls(issue, { ...origin, originating_fence: 3 }, open.request, saved.receipt, credential, complete,
    slotStopProof());
  assert.equal(readFileSync(dirty, 'utf8'), 'retained work');
  const purged = await issue('/runtime/agents/' + slot + '/purge', {
    authority_fence: 4, provenance: { ...origin, originating_fence: 4 },
    request: { rt_op_id: operation.slotPurge, slot, worktree },
  });
  assert.deepEqual(purged, { authority_fence: 4, receipt: { rt_op_id: operation.slotPurge, slot } });
  assert.equal(existsSync(resources.home), false);
  assert.equal(existsSync(resources.worktree_path), false);
  complete('slot-purge-removes-live-paths');
  return { slotSha256: sha256(slot), bootId: runtime.boot_id, fence: purged.authority_fence,
    operationSha256: sha256(operation.slotPurge), outcome: 'purged' };
}

export async function probe(onStage = () => {}) {
  const completed = [];
  const complete = (check) => {
    assert.equal(check, checks[completed.length]);
    completed.push(check);
    onStage(checks[completed.length] ?? 'complete');
  };
  onStage('runtime-ready');
  const secret = randomBytes(32).toString('hex');
  const token = process.env.CHRONO_RUNTIME_CONTROL_TOKEN;
  const homeIdentity = process.env.CHRONO_RUNTIME_HOME_IDENTITY;
  const base = 'http://127.0.0.1:9090';
  const { bootstrapPath, bootstrapRequest, assertInstallReceipt, assertReadiness, negotiatedStatus,
    requestHttp, responseJson } = await import('./runtime-bootstrap-probe.mjs');
  assert.match(token, /^[0-9a-f]{64}$/);
  assert.match(homeIdentity, /^[A-Za-z0-9_-]{43}$/);
  let ready;
  for (let attempt = 0; ; attempt += 1) {
    try {
      const response = await fetch(base + '/readyz', { signal: AbortSignal.timeout(1000), redirect: 'error' });
      assert.equal(response.status, 200);
      ready = await responseJson(response);
      break;
    } catch {
      assert.ok(attempt < 29, 'runtime did not become provisioned');
      await delay(1000);
    }
  }
  assertReadiness(ready, 'provisioned');
  onStage(checks[0]);
  const artifacts = {};
  for (const [name, path] of Object.entries({
    runtime: '/usr/local/bin/layer4-runtime',
    gh: '/usr/local/bin/gh',
    launcher: '/usr/local/lib/node_modules/@openai/codex/bin/codex.js',
    native: '/usr/local/lib/node_modules/@openai/codex/node_modules/@openai/codex-linux-x64/vendor/x86_64-unknown-linux-musl/bin/codex',
    acp: '/usr/local/bin/codex-acp',
  })) artifacts[name] = sha256(readFileSync(path));
  if (process.env.CMA_RUNTIME_NATIVE_PACKAGE_PROOF === '1') {
    const vendor = '/usr/local/lib/node_modules/@openai/codex/node_modules/@openai/codex-linux-x64/vendor/x86_64-unknown-linux-musl';
    for (const [name, relative] of Object.entries({
      codeModeHost: 'bin/codex-code-mode-host',
      bwrap: 'codex-resources/bwrap',
      rg: 'codex-path/rg',
    })) artifacts[name] = sha256(readFileSync(vendor + '/' + relative));
  }
  artifacts.codexVersion = installedCodexVersion('/home/cma');
  const acpVersion = execFileSync('/usr/local/bin/codex-acp', ['--version'], { encoding: 'utf8', timeout: 10000, stdio: ['ignore', 'pipe', 'pipe'] }).trim();
  artifacts.acpVersion = /^cma-codex-acp ([0-9]+\.[0-9]+\.[0-9]+)$/.exec(acpVersion)?.[1];
  const ghVersion = execFileSync('/usr/local/bin/gh', ['--version'], { encoding: 'utf8', timeout: 10000, stdio: ['ignore', 'pipe', 'pipe'] });
  artifacts.ghVersion = /^gh version ([0-9]+\.[0-9]+\.[0-9]+) /.exec(ghVersion)?.[1];
  Object.assign(artifacts, runtimeToolVersions(localToolRunner));
  complete('installed-artifacts');
  assert.equal(process.getuid(), 10001);
  assert.throws(() => writeFileSync('/usr/local/cma-ci-write-refusal', 'refused'));
  complete('non-root-read-only');
  initializeEmptyVolume(onStage);
  initializeEmptyVolume(onStage, true);
  complete('empty-volume-initialization');
  const runtime = await negotiatedStatus(base, { t: 'runtime_status',
    sandbox_id: process.env.CHRONO_SANDBOX_ID, generation: 1, home_identity: homeIdentity },
    token, ready.boot_id);
  const credential = { value: secret, custody_generation: 1 };
  // The detached writer remains an adopted supervisor child after installation.
  const writer = [
    'import os,time', 'pid=os.fork()', 'if pid: os._exit(0)', 'os.setsid()',
    'pid=os.fork()', 'if pid: os._exit(0)', 'n=0',
    'while True:', ' n+=1',
    ' with open("/home/cma/ci-writer-next", "w") as f: f.write(str(n))',
    ' os.replace("/home/cma/ci-writer-next", "/home/cma/ci-writer")',
    ' time.sleep(0.02)',
  ].join('\n');
  const request = bootstrapRequest(runtime, secret, [
    'test "$(id -u)" = 10001 && test -z "${CHRONO_SANDBOX_ID+x}"',
    "python3 -c '" + writer + "' </dev/null >/dev/null 2>&1",
  ]);
  request.request.rt_op_id = operation.bootstrap;
  const bootstrap = async () => {
    const reply = await requestHttp(base + bootstrapPath, request, token);
    assert.equal(reply.status, 200);
    return responseJson(reply, [secret, token]);
  };
  const installed = await bootstrap();
  assertInstallReceipt(installed, request);
  assert.deepEqual(await bootstrap(), installed);
  complete('fenced-bootstrap-replay');
  const workspace = await workspaceProof(base, token, runtime, requestHttp, responseJson);
  complete('workspace-replay-retains-files');
  const slot = await slotProof(base, token, runtime, workspace, credential, requestHttp, responseJson, complete);
  await githubProxyProbe(credential, async (fixture) => {
    const generation = fixture.custody_generation;
    const fence = generation + 1;
    const rt_op_id = generation === 2 ? operation.github2 : operation.github3;
    const response = await requestHttp(base + '/runtime/control', {
      t: 'rotate_credential', d: { authority_fence: fence,
        provenance: { originating_fence: fence, runtime },
        request: { rt_op_id, credential: { value: fixture.value, custody_generation: generation } } },
    }, token);
    assert.equal(response.status, 200);
    assert.deepEqual(await responseJson(response, [token, fixture.value]),
      { t: 'rotate_credential', d: { authority_fence: fence, receipt: { rt_op_id, installed: true } } });
    // The isolated GitHub fixture still expects its original test-only callback shape.
    return { t: 'credential', operation_id: fixture.operation_id, installed: true };
  });
  complete('github-api-proxy');
  const counter = () => readFileSync('/home/cma/ci-writer', 'utf8');
  await waitForWriterProgress(counter);
  complete('daemon-writer-active');
  const agentHome = '/home/cma/.cma/agents/ci-agent/home';
  const retained = [
    [`${agentHome}/sessions/ci-history`, 'retained-conversation-fixture'],
    [`${agentHome}/config.toml`, 'model = "retained-fixture"\n'],
    [`${agentHome}/skills/fixture/SKILL.md`, 'retained-skill-fixture'],
    ['/home/cma/.cma/provider/codex/auth.json', '{"fixture":"retained-auth-fixture"}'],
    [`${agentHome}/tmp/retained`, 'retained-other-temporary-content'],
    [`${agentHome}/tmp/arg0-sibling/retained`, 'retained-adjacent-content'],
    [`${agentHome}/tmp/arg0-linux-sibling/retained`, 'retained-new-adjacent-content'],
  ];
  for (const [path, bytes] of retained) {
    mkdirSync(join(path, '..'), { recursive: true });
    writeFileSync(path, bytes, { mode: 0o600 });
  }
  symlinkSync('/home/cma/.cma/provider/codex/auth.json', `${agentHome}/auth.json`);
  assert.equal(execFileSync('codex', ['--version'], {
    encoding: 'utf8', timeout: 10000, stdio: ['ignore', 'pipe', 'pipe'],
    env: { ...process.env, HOME: agentHome, CODEX_HOME: agentHome },
  }).trim(), artifacts.codexVersion);
  if (artifacts.codexVersion === 'codex-cli 0.165.0') {
    const { codexAliases } = await import('./omarchy-codex-aliases.mjs');
    await codexAliases(agentHome, artifacts.codexVersion, onStage);
  } else {
    const aliasRoot = `${agentHome}/tmp/arg0`;
    const aliases = readdirSync(aliasRoot, { recursive: true, withFileTypes: true }).filter((entry) => entry.isSymbolicLink());
    assert.deepEqual(aliases.map((entry) => entry.name).sort(), ['apply_patch', 'applypatch', 'codex-execve-wrapper', 'codex-linux-sandbox']);
    for (const entry of aliases) assert.equal(readlinkSync(join(entry.parentPath, entry.name)), '/usr/local/lib/node_modules/@openai/codex/node_modules/@openai/codex-linux-x64/vendor/x86_64-unknown-linux-musl/bin/codex');
  }
  complete('agent-home-helper-aliases');
  const toolDirectory = '/home/cma/ci-user-tools/bin with spaces';
  mkdirSync(toolDirectory, { recursive: true });
  writeFileSync(join(toolDirectory, 'cma-shell-path-fixture'), '#!/bin/sh\nprintf "cma-shell-path-ok\\n"\n', { mode: 0o700 });
  assertAgentShellPath(agentHome, toolDirectory);
  writeFileSync(join(agentHome, '.profile'), 'PATH="/home/cma/owner-profile-bin:$PATH"\nexport PATH\n');
  assert.equal(execFileSync('/bin/bash', ['-lc', '/usr/bin/printf "%s" "$PATH"'], {
    encoding: 'utf8', timeout: 10000, stdio: ['ignore', 'pipe', 'pipe'],
    env: { ...process.env, HOME: agentHome, CODEX_HOME: agentHome },
  }), `/home/cma/owner-profile-bin:${process.env.PATH}`);
  complete('agent-shell-inherited-path');
  for (const [path, bytes] of retained) assert.equal(readFileSync(path, 'utf8'), bytes);
  assert.equal(readlinkSync(agentHome + '/auth.json'), '/home/cma/.cma/provider/codex/auth.json');
  await waitForWriterProgress(counter);
  complete('retained-home-content');
  return { checks: completed, artifacts, slot };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  let stage = 'runtime-ready';
  try { process.stdout.write(`${JSON.stringify(await probe((value) => { stage = value; }))}\n`); }
  catch { process.stderr.write(`runtime image probe failed at ${stage}; raw runtime data withheld\n`); process.exitCode = 1; }
}
