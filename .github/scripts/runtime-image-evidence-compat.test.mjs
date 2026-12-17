import assert from 'node:assert/strict';
import test from 'node:test';
import { execFileSync, spawnSync } from 'node:child_process';
import { copyFileSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { qualifySlotControls, slotConversationShell, waitForWriterProgress } from './runtime-image-probe.mjs';
import { assertPublicHomeSeed, sha256 } from './runtime-home-probe.mjs';
import { assertInstallReceipt, assertInstallReplay, bootstrapPayloadSha256, bootstrapRequest, responseJson, validateLedgerStatus } from './runtime-bootstrap-probe.mjs';
import { pins, probeModules, validateEvidence, validateHistoricalEvidence } from './runtime-image-evidence.mjs';

// Reviewer #1742 reproduction: a complete pre-change v1 record bound to its
// original commit/image, with the eight original artifact fields. This frozen
// synthetic fixture follows fa292b834; it is not deployment acceptance evidence.
const historical = JSON.parse(readFileSync(new URL('./fixtures/runtime-image-evidence-v1.json', import.meta.url), 'utf8'));
const originalPins = new URL('./fixtures/runtime-image-evidence-v1.Dockerfile', import.meta.url);
const expected = pins(readFileSync(originalPins, 'utf8'));
const current = () => {
  const value = structuredClone(historical);
  value.schema = 'cma-runtime-image-v2';
  Object.assign(value.proof.artifacts, { psVersion: '4.0.4', jqVersion: '1.7' });
  return value;
};
const read = value => validateHistoricalEvidence(value, historical.commit, historical.image.Id, expected);

test('bootstrap fingerprint matches the receiver tuple and excludes transport authority and credential value', () => {
  // SHA-256 from the receiver tuple serialized from Rust BootstrapRuntimePayload.
  const expected = '7a4e68e99a5b6c610aeb30ec370a6f3b90530c1d1a06a72c3319d30fc7e7cf26';
  const commands = ['printf "fixture"', 'λ'];
  const first = bootstrapRequest({}, 'fixture', commands);
  const retry = bootstrapRequest({ boot_id: 'b'.repeat(32) }, 'rotated-fixture', commands, 2);
  assert.equal(bootstrapPayloadSha256(first.request), expected);
  assert.equal(bootstrapPayloadSha256(retry.request), expected);
  retry.request.credential.custody_generation = 2;
  assert.notEqual(bootstrapPayloadSha256(retry.request), expected);
  first.request.install.commands = ['printf "fixture" '];
  assert.notEqual(bootstrapPayloadSha256(first.request), expected);
});

test('runtime response readback bounds bytes before decoding and rejects sensitive output', async () => {
  const exact = '{"ok":true}'.padEnd(32768);
  assert.deepEqual(await responseJson(new Response(exact)), { ok: true });
  let cancelled = false;
  const stream = new ReadableStream({
    start(controller) { controller.enqueue(Buffer.from(exact + ' ')); },
    cancel() { cancelled = true; },
  });
  await assert.rejects(responseJson(new Response(stream)), /exceeds the byte limit/);
  assert.equal(cancelled, true);
  await assert.rejects(responseJson(new Response(Buffer.from([0xff]))), TypeError);
  await assert.rejects(responseJson(new Response('{"value":"private-marker"}'), ['private-marker']));
});

test('restart status accepts only the absent owner watermark for the current receiver', () => {
  const identity = { sandbox_id: 'sandbox-fixture', generation: 2, home_identity: 'a'.repeat(43) };
  const receiver = { ...identity, boot_id: '2'.repeat(32) };
  const status = { ...receiver, installation_ready: true, credential_ready: false,
    restore_pending: false, agent_processes: 0, agent_skill_install: true, agent_model_catalog: true };
  const ledger = { format: 'indexed', counters: { store_id: '00000000-0000-0000-0000-000000000001',
    revision: 1, receipt_scopes: 1, operations: 1, terminal: 1, max_terminal_per_scope: 1,
    admitted: 0, started: 0, indeterminate: 0, authority: 1, logical_processes: 0,
    allocated_bytes: 4096, maximum_bytes: 4096 } };
  const watermark = { receiver, record: { state: 'absent' } };
  const withWatermark = owner_watermark => validateLedgerStatus(
    { runtime_contract: '4', runtime: { ...status, owner_watermark }, ledger },
    identity, '1'.repeat(32), { installed: true, credentialed: false },
  );
  assert.equal(withWatermark(watermark).boot_id, status.boot_id);
  for (const field of Object.keys(receiver)) {
    assert.throws(() => withWatermark({ ...watermark, receiver: { ...receiver, [field]: 'other' } }));
  }
  assert.throws(() => withWatermark(null));
  assert.throws(() => withWatermark({ ...watermark, record: { state: 'present', retired: false } }));
  assert.throws(() => withWatermark({ ...watermark, unexpected: true }));
});

test('the slot fixture reopens the exact conversation recorded in the retained Agent home', () => {
  const root = mkdtempSync(join(tmpdir(), 'cma-slot-fixture-'));
  const home = join(root, 'home');
  const cwd = join(root, 'worktree');
  const call = (method, params = {}) => spawnSync('/bin/sh', ['-c', slotConversationShell], {
    cwd, env: { ...process.env, HOME: home }, encoding: 'utf8',
    input: JSON.stringify({ jsonrpc: '2.0', id: 1, method, params }) + '\n',
  });
  try {
    mkdirSync(home);
    mkdirSync(cwd);
    const opened = call('session/new');
    assert.equal(opened.status, 0);
    const { sessionId } = JSON.parse(opened.stdout).result;
    const record = join(home, 'sessions', 'rollout.jsonl');
    assert.ok(lstatSync(record, { throwIfNoEntry: false })?.isFile(), 'session/new must persist a retained conversation record');
    assert.equal(JSON.parse(readFileSync(record, 'utf8')).payload.id, sessionId);
    assert.notEqual(call('session/new').status, 0);
    assert.equal(call('session/load', { sessionId }).status, 0);
    assert.notEqual(call('session/load', { sessionId: 'other-conversation' }).status, 0);
    rmSync(record);
    assert.notEqual(call('session/load', { sessionId }).status, 0);
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test('v4 slot qualification verifies preparation, isolated stop and retained restart receipts', async () => {
  const provenance = { originating_fence: 3, workspace_id: 'workspace-fixture', runtime: {
    sandbox_id: 'sandbox-fixture', generation: 1, home_identity: 'a'.repeat(43), boot_id: 'b'.repeat(32),
  } };
  const slot = 'agent-fixture';
  const launch = { program: '/bin/sh', args: ['-c', 'exit 0'] };
  const plan = { launch, resources: { agent_id: slot, worktree: { workspace: 'project', name: slot }, base: 'a'.repeat(40) } };
  const credential = { value: 'synthetic-credential', custody_generation: 1 };
  const resources = { agent_id: slot, worktree_path: '/project/.worktrees/agent-fixture',
    home: '/agents/agent-fixture/home', branch: 'agent-fixture', base_commit: plan.resources.base };
  const conversation_id = 'retained-conversation';
  const reopened = { agent_id: slot, conversation_id };
  const output_stream_id = '12345678-1234-4234-8234-123456789abc';
  const commands = [
    ['prepare_agent_resources_v4', { credential, resources: plan.resources, conversation_id, launch }, { resources, conversation_id, output_stream_id }],
    ['stop_agent', { slot }, { slot, live_processes: 0 }],
    ['restart_agent', { agent: { ...reopened, cwd: resources.worktree_path, home: resources.home, launch } }, { reopened }],
  ];
  const complete = ['slot-prepare-retains-identity', 'slot-restart-retains-conversation'];
  for (const fault of [null, 'prepare-refused', 'prepare-mismatch', 'prepare-missing-stream', 'prepare-invalid-stream',
    'prepare-nil-stream', 'prepare-extra-field', 'ordinary-session', 'slot-cgroup', 'missing-start',
    'orphan-survived', 'unreadable-stat', 'restart-refused', 'restart-mismatch', 'pid-reused', 'zombie']) {
    const checks = [];
    const opIds = new Set();
    const writerReads = [0, 0];
    const read = (path, encoding) => {
      assert.equal(encoding, 'utf8');
      const stopped = opIds.size === 2;
      assert.ok(opIds.size === 1 || stopped);
      if (path === '/home/cma/ci-writer') return String(++writerReads[Number(stopped)]);
      if (path === '/home/cma/ci-slot-orphan') return '24\n';
      if (path === '/proc/1/cgroup') return '0::/\n';
      if (path === '/proc/24/cgroup') return fault === 'slot-cgroup' ? '0::/slot\n' : '0::/\n';
      assert.equal(path, '/proc/24/stat');
      if (stopped && fault === 'unreadable-stat') throw Object.assign(new Error('denied'), { code: 'EACCES' });
      if (stopped && !['orphan-survived', 'pid-reused', 'zombie'].includes(fault))
        throw Object.assign(new Error('gone'), { code: 'ENOENT' });
      const session = fault === 'ordinary-session' ? 12 : 24;
      const state = stopped && fault === 'zombie' ? 'Z' : 'S';
      const start = stopped && fault === 'pid-reused' ? '9007199254740993' : '9007199254740992';
      const prefix = [`24 (name ) with spaces) ${state} 4 24 ${session}`, ...Array(15).fill(0)];
      return fault === 'missing-start' ? prefix.join(' ') : [...prefix, start, 0].join(' ');
    };
    const issue = async (path, { t, d }) => {
      assert.equal(path, '/runtime/control');
      const [tag, payload, receipt] = commands[opIds.size];
      assert.equal(t, tag);
      const { rt_op_id, ...request } = d.request;
      assert.match(rt_op_id, /^[0-9a-f]{64}$/);
      assert.ok(!opIds.has(rt_op_id));
      opIds.add(rt_op_id);
      assert.deepEqual(d, { authority_fence: 3, provenance, request: { rt_op_id, ...payload } });
      const response = { t, d: { authority_fence: 3, receipt: { rt_op_id, ...structuredClone(receipt) } } };
      if (t === 'prepare_agent_resources_v4' && fault === 'prepare-refused') throw new Error('prepare refused');
      if (t === 'restart_agent' && fault === 'restart-refused') throw new Error('restart refused');
      if (t === 'prepare_agent_resources_v4' && fault === 'prepare-mismatch') response.d.receipt.resources.home = '/other/home';
      if (fault === 'prepare-missing-stream') delete response.d.receipt.output_stream_id;
      if (fault === 'prepare-invalid-stream') response.d.receipt.output_stream_id = 'invalid';
      if (fault === 'prepare-nil-stream') response.d.receipt.output_stream_id = '00000000-0000-0000-0000-000000000000';
      if (fault === 'prepare-extra-field') response.d.receipt.unexpected = true;
      if (t === 'restart_agent' && fault === 'restart-mismatch') response.d.receipt.reopened.conversation_id = 'new-conversation';
      return response;
    };
    const run = qualifySlotControls(issue, provenance, plan, { resources, conversation_id }, credential,
      value => checks.push(value), read);
    const success = [null, 'pid-reused', 'zombie'].includes(fault);
    if (success) await assert.doesNotReject(run, 'a closed slot with an advancing independent writer must qualify');
    else if (fault === 'unreadable-stat') await assert.rejects(run, { code: 'EACCES' });
    else await assert.rejects(run, fault.endsWith('refused') ? / refused$/ : { code: 'ERR_ASSERTION' });
    const prepared = !fault?.startsWith('prepare');
    const stopped = prepared && !['ordinary-session', 'slot-cgroup', 'missing-start'].includes(fault);
    const restarted = stopped && !['orphan-survived', 'unreadable-stat'].includes(fault);
    assert.equal(opIds.size, restarted ? 3 : stopped ? 2 : 1);
    assert.deepEqual(checks, complete.slice(0, success ? 2 : prepared ? 1 : 0));
    assert.deepEqual(writerReads, [prepared ? 2 : 0, restarted ? 2 : 0]);
  }
});

test('historical v1 passes its original artifact rules and valid v2 passes the new rules', () => {
  assert.ok(!Object.hasOwn(historical.proof.artifacts, 'psVersion'));
  assert.ok(!Object.hasOwn(historical.proof.artifacts, 'jqVersion'));
  assert.doesNotThrow(() => read(historical));
  assert.doesNotThrow(() => read(current()));
});

test('v2 requires both tool versions and rejects malformed versions', () => {
  for (const field of ['psVersion', 'jqVersion']) {
    const missing = current();
    delete missing.proof.artifacts[field];
    assert.throws(() => read(missing));
    for (const version of ['', 'not-a-version', null, 1]) {
      const invalid = current();
      invalid.proof.artifacts[field] = version;
      assert.throws(() => read(invalid));
    }
  }
  assert.throws(() => read({ ...historical, schema: 'cma-runtime-image-v2' }));
});

test('unknown schemas fail without fallback and v1 retains its exact artifact shape', () => {
  for (const schema of ['cma-runtime-image-v3', '', null, 1, '__proto__']) {
    assert.throws(() => read({ ...current(), schema }), /unsupported runtime image evidence schema/);
  }
  const absent = current();
  delete absent.schema;
  assert.throws(() => read(absent));
  assert.throws(() => read({ ...current(), schema: 'cma-runtime-image-v1' }));
});

test('current release admission refuses immutable historical contract-3 records', () => {
  for (const value of [historical, current()]) {
    assert.throws(() => validateEvidence(value, historical.commit, historical.image.Id, expected));
    assert.doesNotThrow(() => read(value));
  }
});

test('both schema profiles preserve original commit, image, artifact, probe and cleanup fences', () => {
  for (const original of [historical, current()]) {
    for (const mutate of [
      v => { v.commit = '0'.repeat(40); },
      v => { v.image.Id = `sha256:${'0'.repeat(64)}`; },
      v => { v.image.Config.Labels['org.opencontainers.image.revision'] = '0'.repeat(40); },
      v => { v.proof.artifacts.native = '0'.repeat(64); },
      v => { v.proof.artifacts.acp = '0'.repeat(64); },
      v => { v.proof.checks.pop(); },
      v => { v.cleanup.containers = 1; },
      v => { v.result = 'fail'; },
    ]) {
      const changed = structuredClone(original);
      mutate(changed);
      assert.throws(() => read(changed));
    }
    const reference = `ghcr.io/chronoaiproject/cma-runtime@sha256:${'9'.repeat(64)}`;
    const published = structuredClone(original);
    published.sourceReference = reference;
    published.image.RepoDigests = [reference];
    validateHistoricalEvidence(published, historical.commit, historical.image.Id, expected, reference);
    published.image.RepoDigests = [];
    assert.throws(() => validateHistoricalEvidence(published, historical.commit, historical.image.Id, expected, reference));
  }
});

test('verify CLI dispatches historical v1 and v2 and refuses incomplete or unknown profiles', () => {
  const directory = realpathSync(mkdtempSync(join(tmpdir(), 'cma-evidence-compat-')));
  try {
    // Only image inspection is simulated. The real verify entrypoint parses and
    // validates each record; no Docker daemon, container or network is used.
    writeFileSync(join(directory, 'docker'), `#!${process.execPath}\n` +
      `const assert = require('node:assert/strict');\n` +
      `assert.deepEqual(process.argv.slice(2), ['image', 'inspect', 'runtime:historical']);\n` +
      `process.stdout.write(${JSON.stringify(JSON.stringify([historical.image]))});\n`, { mode: 0o700 });
    // Run the unchanged current reader beside the historical manifest pins.
    // A new runtime bundle must not rewrite this frozen v1 evidence.
    const scripts = join(directory, '.github/scripts');
    mkdirSync(scripts, { recursive: true });
    mkdirSync(join(directory, 'api/crates/layer4-runtime'), { recursive: true });
    copyFileSync(originalPins, join(directory, 'api/crates/layer4-runtime/Dockerfile'));
    for (const name of ['runtime-image-evidence.mjs', ...probeModules]) {
      copyFileSync(new URL(name, import.meta.url), join(scripts, name));
    }
    const script = join(scripts, 'runtime-image-evidence.mjs');
    const missingPs = current();
    delete missingPs.proof.artifacts.psVersion;
    const missingJq = current();
    delete missingJq.proof.artifacts.jqVersion;
    for (const [value, status] of [
      [historical, 0], [current(), 0], [missingPs, 1], [missingJq, 1],
      [{ ...historical, schema: 'cma-runtime-image-v2' }, 1],
      [{ ...current(), schema: 'cma-runtime-image-v3' }, 1],
    ]) {
      const output = join(directory, 'evidence.json');
      writeFileSync(output, JSON.stringify(value), { mode: 0o600 });
      const result = spawnSync(process.execPath, [script, 'verify-historical', 'runtime:historical', historical.commit, output], {
        cwd: dirname(script), env: { ...process.env, PATH: `${directory}:${process.env.PATH}` },
        encoding: 'utf8', timeout: 10000,
      });
      assert.ifError(result.error);
      assert.equal(result.signal, null);
      assert.equal(result.status, status, result.stderr);
      if (status === 0) assert.match(result.stdout, /contract and exact cleanup passed/);
      else assert.equal(result.stderr, 'Runtime image evidence is not passing; raw diagnostics withheld\n');
    }
  } finally { rmSync(directory, { recursive: true, force: true }); }
});

test('Omarchy workflow entry point reaches image admission and refuses the retired contract', () => {
  const directory = realpathSync(mkdtempSync(join(tmpdir(), 'cma-omarchy-contract-test-')));
  try {
    const image = JSON.stringify([historical.image]);
    const inspected = join(directory, 'inspected');
    writeFileSync(join(directory, 'docker'), [
      '#!' + process.execPath,
      "const assert = require('node:assert/strict');",
      "const { writeFileSync } = require('node:fs');",
      'const args = process.argv.slice(2);',
      "if (args[0] === 'image') {",
      "  assert.deepEqual(args, ['image', 'inspect', 'cma-runtime-omarchy:ci']);",
      '  writeFileSync(' + JSON.stringify(inspected) + ', args.at(-1));',
      '  process.stdout.write(' + JSON.stringify(image) + ');',
      '} else {',
      "  assert.ok(args[0] === 'ps' || (args[0] === 'volume' && args[1] === 'ls'));",
      '}',
    ].join('\n'), { mode: 0o700 });
    const output = join(directory, 'evidence', 'runtime-contract.json');
    const script = fileURLToPath(new URL('./omarchy-contract.mjs', import.meta.url));
    const result = spawnSync(process.execPath, [script, historical.commit, output], {
      env: { ...process.env, PATH: directory + delimiter + process.env.PATH },
      encoding: 'utf8', timeout: 10000,
    });
    assert.ifError(result.error);
    assert.equal(result.status, 1);
    assert.equal(result.stdout, '');
    assert.match(result.stderr, /^Runtime image campaign failed at image-admission; raw diagnostics withheld/m);
    assert.equal(readFileSync(inspected, 'utf8'), 'cma-runtime-omarchy:ci');
    const evidence = JSON.parse(readFileSync(output, 'utf8'));
    assert.equal(evidence.schema, 'cma-runtime-image-v4');
    assert.equal(evidence.result, 'fail');
    assert.equal(evidence.commit, historical.commit);
    assert.equal(evidence.image, null);
    assert.deepEqual(evidence.cleanup, { containers: 0, volumes: 0 });
  } finally { rmSync(directory, { recursive: true, force: true }); }
});

test('public seed requires materialized NyxID aliases and preserves their exact content', () => {
  const root = mkdtempSync(join(tmpdir(), 'cma-public-seed-test-'));
  const source = join(root, 'image-home');
  const seed = join(root, 'public-seed');
  const skill = join(source, '.codex', 'skills', 'nyxid');
  try {
    mkdirSync(join(skill, 'references'), { recursive: true });
    mkdirSync(join(skill, 'scripts'));
    writeFileSync(join(skill, 'references', 'post-install.md'), 'public install instructions');
    writeFileSync(join(skill, 'scripts', 'inspect.sh'), 'public executable script', { mode: 0o755 });
    symlinkSync('references/post-install.md', join(skill, 'POST_INSTALL.md'));
    symlinkSync('scripts', join(skill, 'tools'));
    assert.throws(() => assertPublicHomeSeed(source), /public home seed must contain only ordinary entries/);
    execFileSync('cp', ['-aL', source, seed], { stdio: ['ignore', 'pipe', 'pipe'] });
    assertPublicHomeSeed(seed);
    assert.ok(lstatSync(join(skill, 'POST_INSTALL.md')).isSymbolicLink());
    assert.ok(lstatSync(join(skill, 'tools')).isSymbolicLink());
    const copied = join(seed, '.codex', 'skills', 'nyxid');
    // GNU cp may preserve alias hardlinks; replace one entry to simulate drift.
    rmSync(join(copied, 'POST_INSTALL.md'));
    writeFileSync(join(copied, 'POST_INSTALL.md'), 'changed instructions');
    assert.throws(() => assertPublicHomeSeed(seed));
    writeFileSync(join(copied, 'POST_INSTALL.md'), readFileSync(join(skill, 'references', 'post-install.md')));
    rmSync(join(copied, 'tools', 'inspect.sh'));
    writeFileSync(join(copied, 'tools', 'inspect.sh'), readFileSync(join(skill, 'scripts', 'inspect.sh')), { mode: 0o644 });
    assert.throws(() => assertPublicHomeSeed(seed));
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test('writer progress waits for scheduling and refuses stopped or truncated counters', async () => {
  let value = '1';
  const started = performance.now();
  const writer = setTimeout(() => { value = '2'; }, 250);
  try {
    assert.equal(await waitForWriterProgress(() => value), '2');
    assert.ok(performance.now() - started >= 200);
  } finally { clearTimeout(writer); }
  for (const frozen of ['1', '', 'invalid']) {
    await assert.rejects(waitForWriterProgress(() => frozen, { timeoutMs: 30, intervalMs: 5 }),
      /background writer did not advance/);
  }
  const observations = ['1', '', '1', '2'];
  assert.equal(await waitForWriterProgress(() => observations.shift(), { intervalMs: 1 }), '2');
});

test('bootstrap retains its original U2 operation key across a higher fence and a new boot', () => {
  const origin = { sandbox_id: 'release-smoke-sandbox', generation: 1,
    home_identity: 'a'.repeat(43), boot_id: 'b'.repeat(32) };
  const first = bootstrapRequest(origin, 'fixture', ['true']);
  const replay = bootstrapRequest({ ...origin, boot_id: 'c'.repeat(32) }, 'fixture', ['true'], 2);
  assert.deepEqual(replay.request, first.request);
  assert.equal(replay.provenance.originating_fence, 1);
  assert.equal(replay.authority_fence, 2);
  assert.notEqual(replay.provenance.runtime.boot_id, first.provenance.runtime.boot_id);
  const payload = value => sha256(JSON.stringify(bootstrapRequest(origin, 'fixture', value).request.install));
  assert.notEqual(payload(['true']), payload(['true ']));
  assert.notEqual(payload(['a', 'bc']), payload(['ab', 'c']));
});

test('installation proof refuses failed commands, receipt drift and rerun marker', () => {
  const request = bootstrapRequest({}, 'fixture', ['true']);
  const workspace = request.request.default_workspace;
  const receipt = { authority_fence: 1, receipt: { rt_op_id: request.request.rt_op_id,
    default_workspace: { workspace_id: workspace.workspace_id, name: workspace.name,
      path: '/fixture', resolved_commit: 'a'.repeat(40) },
    install_commands: [{ index: 0, exit_code: 0, stdout_sha256: sha256(''), stderr_sha256: sha256('') }] } };
  assertInstallReceipt(receipt, request);
  assertInstallReplay(structuredClone(receipt), receipt, 'installed\n');
  for (const mutate of [
    (v) => { v.authority_fence = 2; }, (v) => { v.receipt.rt_op_id = 'other'; },
    (v) => { v.receipt.default_workspace.workspace_id = 'other'; },
    (v) => { v.receipt.install_commands = []; },
    (v) => { v.receipt.install_commands[0].index = 1; },
    (v) => { v.receipt.install_commands[0].exit_code = 1; },
    (v) => { v.receipt.install_commands[0].stdout_sha256 = 'raw output'; },
    (v) => { v.extra = true; },
  ]) {
    const changed = structuredClone(receipt);
    mutate(changed);
    assert.throws(() => assertInstallReceipt(changed, request));
    assert.throws(() => assertInstallReplay(changed, receipt, 'installed\n'));
  }
  for (const marker of ['', 'installed', 'installed\ninstalled\n']) {
    assert.throws(() => assertInstallReplay(receipt, receipt, marker));
  }
});
