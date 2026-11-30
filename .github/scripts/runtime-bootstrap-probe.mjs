import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { randomBytes, randomUUID } from 'node:crypto';
import { existsSync, lstatSync, mkdtempSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { createConnection, createServer } from 'node:net';
import { join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { pathToFileURL } from 'node:url';
import { assertPublicHomeSeed, sha256 } from './runtime-image-probe.mjs';

const executable = '/usr/local/bin/layer4-runtime';
export const historicalBootstrapChecks = [
  'bootstrap-native-initialization', 'bootstrap-waiting-no-listener',
  'bootstrap-wrong-pod-refused', 'bootstrap-stdin-assignment',
  'bootstrap-exact-replay', 'bootstrap-conflicting-config-refused',
  'bootstrap-http-auth-status', 'bootstrap-agent-resource-capability', 'bootstrap-install-once',
  'bootstrap-fresh-process-waiting', 'bootstrap-old-assignment-refused',
  'bootstrap-retained-installation', 'bootstrap-retained-install-replay',
];
export const bootstrapChecks = historicalBootstrapChecks.map(check =>
  check === 'bootstrap-agent-resource-capability' ? 'bootstrap-contract-negotiated' : check)
  .concat('bootstrap-stale-fence', 'bootstrap-v3-refused', 'bootstrap-archive-route-absent');
export const bootstrapStages = [...bootstrapChecks, 'bootstrap-process-stop', 'bootstrap-complete'];
const fields = (value, keys) => assert.deepEqual(Object.keys(value).sort(), [...keys].sort());

export function assignmentDigest(request) {
  const canonical = { version: request.version, pod_uid: request.pod_uid,
    environment: Object.fromEntries(Object.entries(request.environment).sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0)) };
  return sha256(Buffer.concat([Buffer.from('cma-provider-effect-v1\0'), Buffer.from(JSON.stringify(canonical))]));
}

export function assertAssignmentReceipt(receipt, request) {
  assert.deepEqual(receipt, { version: 1, pod_uid: request.pod_uid, request_sha256: assignmentDigest(request) });
}

// A pool process starts without any tenant identity or credential in its environment.
export function waitingEnvironment(podUid, socket, temporary) {
  return { PATH: '/usr/local/bin:/usr/bin:/bin', LANG: 'C.UTF-8',
    CHRONO_RUNTIME_POD_UID: podUid, CHRONO_RUNTIME_BOOTSTRAP_SOCKET: socket, TMPDIR: temporary };
}

export function assignRuntime(request, environment, accepted = true, command = spawnSync) {
  const result = command(executable, ['--assign-runtime'], {
    env: environment, input: JSON.stringify(request), encoding: 'utf8',
    timeout: 15000, maxBuffer: 65536, stdio: ['pipe', 'pipe', 'pipe'],
  });
  assert.ok(!result.error && !result.signal, 'assignment command did not finish');
  for (const output of [result.stdout, result.stderr]) {
    assert.equal(typeof output, 'string');
    assert.ok(!output.includes(request.environment.CHRONO_RUNTIME_CONTROL_TOKEN));
    assert.ok(!output.includes('CHRONO_RUNTIME_CONTROL_TOKEN'));
  }
  assert.equal(result.status, accepted ? 0 : 2);
  if (!accepted) {
    assert.equal(result.stdout, '');
    assert.ok(result.stderr.includes('runtime assignment was rejected'), 'assignment was not refused by the running server');
    return;
  }
  const receipt = JSON.parse(result.stdout);
  assertAssignmentReceipt(receipt, request);
  return receipt;
}

export function statusRequest(request) {
  return { t: 'runtime_status', sandbox_id: request.environment.CHRONO_SANDBOX_ID,
    generation: Number(request.environment.CHRONO_RUNTIME_GENERATION),
    home_identity: request.environment.CHRONO_RUNTIME_HOME_IDENTITY };
}

export const bootstrapPath = '/runtime/bootstrap';
export const ledgerMediaType = 'application/vnd.cma.runtime-ledger-status.v4+json';
const hex = /^[0-9a-f]{64}$/;
const bootId = /^[0-9a-f]{32}$/;
const counterNames = ['revision', 'receipt_scopes', 'operations', 'terminal',
  'max_terminal_per_scope', 'admitted', 'started', 'indeterminate', 'authority',
  'logical_processes', 'allocated_bytes', 'maximum_bytes'];

// Fixed U2 supervisor_operation_key("bootstrap") from
// ("release-smoke-sandbox", "release-smoke-operation", 1).
const bootstrapOperation = 'ed9efb69a607a466700bc5d49675e5cd3238708c6958a31f823338db5da7f5e6';
export function bootstrapRequest(runtime, value, commands, fence = 1) {
  return {
    authority_fence: fence,
    provenance: { originating_fence: 1, runtime },
    request: {
      rt_op_id: bootstrapOperation,
      credential: { value, custody_generation: 1 },
      install: { commands, timeout_s: 30, total_timeout_s: 60, output_limit: 4096 },
      default_workspace: { workspace_id: 'release-smoke-workspace', name: 'ci-bootstrap',
        source: { type: 'init' }, clone_depth: 1 },
    },
  };
}

export function assertInstallReceipt(response, envelope) {
  fields(response, ['authority_fence', 'receipt']);
  assert.equal(response.authority_fence, envelope.authority_fence);
  const receipt = response.receipt;
  fields(receipt, ['rt_op_id', 'default_workspace', 'install_commands']);
  assert.equal(receipt.rt_op_id, envelope.request.rt_op_id);
  const workspace = receipt.default_workspace;
  assert.equal(workspace.workspace_id, envelope.request.default_workspace.workspace_id);
  assert.equal(workspace.name, envelope.request.default_workspace.name);
  assert.match(workspace.resolved_commit, /^[0-9a-f]{40}$/);
  assert.equal(receipt.install_commands.length, envelope.request.install.commands.length);
  for (const [index, command] of receipt.install_commands.entries()) {
    fields(command, ['index', 'exit_code', 'stdout_sha256', 'stderr_sha256']);
    assert.equal(command.index, index);
    assert.equal(command.exit_code, 0);
    assert.match(command.stdout_sha256, hex);
    assert.match(command.stderr_sha256, hex);
  }
}

export function assertInstallReplay(response, original, marker, fence = original.authority_fence) {
  assert.deepEqual(response, { authority_fence: fence, receipt: original.receipt });
  assert.equal(marker, 'installed\n');
}

export function validateLedgerStatus(value, runtime, previousBoot, expected = {}) {
  fields(value, ['runtime_contract', 'runtime', 'ledger']);
  assert.equal(value.runtime_contract, '4');
  const { ledger, runtime: status } = value;
  for (const field of ['sandbox_id', 'generation', 'home_identity']) assert.equal(status[field], runtime[field]);
  const capabilityFlags = ['agent_browser', 'agent_filesystem', 'agent_attachment_upload',
    'agent_skill_install', 'agent_skill_upgrade', 'agent_model_catalog', 'agent_resource_preparation',
    'agent_process_restart', 'exact_github_credential_route', 'github_repository_scope'];
  const coreFields = ['sandbox_id', 'generation', 'home_identity', 'boot_id',
    'installation_ready', 'credential_ready', 'restore_pending', 'agent_processes'];
  fields(status, [...coreFields, ...capabilityFlags.filter(field => Object.hasOwn(status, field))]);
  for (const field of capabilityFlags) if (Object.hasOwn(status, field)) assert.equal(typeof status[field], 'boolean');
  assert.equal(status.agent_skill_install, true);
  assert.equal(status.agent_model_catalog, true);
  assert.match(status.boot_id, bootId);
  if (runtime.boot_id !== undefined) assert.equal(status.boot_id, runtime.boot_id);
  if (previousBoot !== undefined) assert.notEqual(status.boot_id, previousBoot);
  assert.equal(status.restore_pending, false);
  assert.equal(typeof status.installation_ready, 'boolean');
  assert.equal(typeof status.credential_ready, 'boolean');
  assert.equal(status.agent_processes, 0);
  if (expected.installed !== undefined) assert.equal(status.installation_ready, expected.installed);
  if (expected.credentialed !== undefined) assert.equal(status.credential_ready, expected.credentialed);
  assert.ok(status.installation_ready || !status.credential_ready);
  fields(ledger, ['format', 'counters']);
  assert.equal(ledger.format, 'indexed');
  const c = ledger.counters;
  fields(c, ['store_id', ...counterNames]);
  assert.match(c.store_id, /^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/);
  assert.notEqual(c.store_id, '00000000-0000-0000-0000-000000000000');
  for (const name of counterNames) assert.ok(Number.isSafeInteger(c[name]) && c[name] >= 0);
  assert.equal(c.operations, c.terminal + c.admitted + c.started + c.indeterminate);
  assert.equal(c.receipt_scopes === 0, c.operations === 0);
  assert.equal(c.max_terminal_per_scope === 0, c.terminal === 0);
  assert.ok(c.receipt_scopes <= c.operations && c.max_terminal_per_scope <= c.terminal);
  assert.ok(c.max_terminal_per_scope <= 256
    && c.max_terminal_per_scope <= c.operations - Math.max(0, c.receipt_scopes - 1)
    && c.terminal <= c.receipt_scopes * c.max_terminal_per_scope);
  assert.ok(c.maximum_bytes > 0 && c.allocated_bytes <= c.maximum_bytes);
  return status;
}

export function validateBootstrapProof(proof, runtimeDigest) {
  fields(proof, ['checks', 'runtime', 'contract']);
  assert.deepEqual(proof.checks, bootstrapChecks);
  assert.match(proof.runtime, hex);
  assert.equal(proof.runtime, runtimeDigest);
  const contract = proof.contract;
  fields(contract, ['negotiated', 'buildInfo', 'initialBoot', 'replayBoot', 'homeSha256',
    'operationSha256', 'payloadSha256', 'receiptSha256', 'originatingFence', 'authorityFence',
    'staleFence', 'terminalOutcome', 'v3Refused', 'archiveRouteAbsent']);
  assert.equal(contract.negotiated, '4');
  fields(contract.buildInfo, ['version', 'source_sha']);
  assert.match(contract.buildInfo.version, /^[0-9A-Za-z.+-]{1,128}$/);
  assert.match(contract.buildInfo.source_sha, /^[0-9a-f]{40}$/);
  assert.match(contract.initialBoot, bootId);
  assert.match(contract.replayBoot, bootId);
  assert.notEqual(contract.initialBoot, contract.replayBoot);
  for (const name of ['homeSha256', 'operationSha256', 'payloadSha256', 'receiptSha256']) {
    assert.match(contract[name], hex);
  }
  assert.equal(contract.originatingFence, 1);
  assert.equal(contract.authorityFence, 2);
  assert.equal(contract.staleFence, 1);
  assert.equal(contract.terminalOutcome, 'completed');
  assert.equal(contract.v3Refused, true);
  assert.equal(contract.archiveRouteAbsent, true);
}

async function availablePort() {
  const server = createServer();
  await new Promise((resolve, reject) => { server.once('error', reject); server.listen(0, '127.0.0.1', resolve); });
  const port = server.address().port;
  await new Promise((resolve, reject) => server.close((error) => error ? reject(error) : resolve()));
  return port;
}

async function connects(options) {
  return new Promise((resolve, reject) => {
    const socket = createConnection(options);
    socket.setTimeout(1000);
    socket.once('connect', () => { socket.destroy(); resolve(true); });
    socket.once('error', (error) => {
      if (['ECONNREFUSED', 'ENOENT'].includes(error.code)) resolve(false);
      else reject(Error('socket connection failed'));
    });
    socket.once('timeout', () => { socket.destroy(); reject(Error('socket connection timed out')); });
  });
}

function startRuntime(environment) {
  const child = spawn(executable, ['--wait-for-assignment'], { env: environment, stdio: 'ignore' });
  const running = { child, result: null };
  running.exited = new Promise((resolve) => {
    child.once('error', () => { running.result = { error: true }; resolve(running.result); });
    child.once('exit', (code, signal) => { running.result = { code, signal }; resolve(running.result); });
  });
  return running;
}

function assertAlive(running) { assert.equal(running.result, null, 'runtime process exited before proof completed'); }

async function waitFor(running, predicate) {
  const deadline = performance.now() + 10000;
  do {
    assertAlive(running);
    if (await predicate()) { assertAlive(running); return; }
    await delay(50);
  } while (performance.now() < deadline);
  assert.fail('runtime did not become ready before the deadline');
}

async function waitForAssignment(running, socket, port) {
  await waitFor(running, async () => {
    if (!existsSync(socket) || !(await connects({ path: socket }))) return false;
    const metadata = lstatSync(socket);
    assert.ok(metadata.isSocket());
    assert.equal(metadata.uid, 10001);
    assert.equal(metadata.mode & 0o777, 0o600);
    return true;
  });
  assert.equal(await connects({ host: '127.0.0.1', port }), false, 'waiting runtime exposed a TCP listener');
}

async function stopRuntime(running, graceful = false) {
  if (!running) return;
  if (!running.result) {
    running.child.kill('SIGTERM');
    for (let attempt = 0; !running.result && attempt < 100; attempt += 1) await delay(50);
    if (!running.result) running.child.kill('SIGKILL');
    await running.exited;
  }
  if (graceful) assert.deepEqual(running.result, { code: 0, signal: null });
}

export async function requestHttp(url, body, token, accept) {
  return await fetch(url, { method: body === undefined ? 'GET' : 'POST',
    headers: { ...(body === undefined ? {} : { 'content-type': 'application/json' }),
      ...(token ? { 'x-cma-runtime-token': token } : {}), ...(accept ? { accept } : {}) },
    body: body === undefined ? undefined : JSON.stringify(body),
    signal: AbortSignal.timeout(15000), redirect: 'error' });
}

export async function responseJson(response, sensitive = []) {
  const chunks = [];
  let size = 0;
  for await (const chunk of response.body) {
    size += chunk.byteLength;
    assert.ok(size <= 32768, 'runtime evidence exceeds the byte limit');
    chunks.push(chunk);
  }
  const text = new TextDecoder('utf-8', { fatal: true }).decode(Buffer.concat(chunks, size));
  assert.ok(sensitive.every(value => !text.includes(value)));
  return JSON.parse(text);
}

export async function negotiatedStatus(base, request, token, expectedBoot, previousBoot, expected) {
  const response = await requestHttp(base + '/runtime/control', request, token, ledgerMediaType);
  assert.equal(response.status, 200);
  assert.equal(response.headers.get('content-type'), ledgerMediaType);
  const status = validateLedgerStatus(await responseJson(response, [token]),
    { sandbox_id: request.sandbox_id, generation: request.generation, home_identity: request.home_identity,
      boot_id: expectedBoot }, previousBoot, expected);
  return { sandbox_id: status.sandbox_id, generation: status.generation,
    home_identity: status.home_identity, boot_id: status.boot_id };
}

async function authenticatedStatus(running, base, request, expected, previousBoot, oldToken) {
  await waitFor(running, async () => {
    try {
      const response = await requestHttp(base + '/readyz');
      await response.arrayBuffer();
      return response.status === 200;
    } catch { return false; }
  });
  const readiness = await (await requestHttp(base + '/readyz')).json();
  assert.equal(readiness.status, 'ready');
  assert.match(readiness.boot_id, bootId);
  const frame = statusRequest(request);
  for (const token of [undefined, 'wrong', ...(oldToken ? [oldToken] : [])]) {
    const refused = await requestHttp(base + '/runtime/control', frame, token, ledgerMediaType);
    assert.equal(refused.status, 401);
    await refused.arrayBuffer();
  }
  return negotiatedStatus(base, frame, request.environment.CHRONO_RUNTIME_CONTROL_TOKEN,
    readiness.boot_id, previousBoot, expected);
}

export async function assertRetiredRoutes(base, token) {
  const formerTags = ['install', 'credential', 'credential_for_receiver', 'bootstrap_restore',
    'prepare_workspace', 'recover_workspace_prepare', 'workspace_setup', 'workspace_removal_support',
    'reconcile_workspace_removal', 'remove_workspace', 'add_worktree', 'remove_worktree',
    'prepare_agent_resources', 'materialize_agent_home', 'install_agent_skill', 'remove_agent_home',
    'open_agent', 'close_agent', 'prove_agent_process_closed', 'close_confirmed_agent_open',
    'fence_agent_restart', 'capture_agent', 'checkpoint', 'checkpoint_for_teardown',
    'resume_checkpoint_writers', 'restore'];
  for (const tag of formerTags) {
    const response = await requestHttp(base + '/runtime/control', { t: tag }, token);
    assert.equal(response.status, 400);
    assert.equal((await responseJson(response, [token])).code, 'unknown_frame');
  }
  // Keep the historical URL entirely inside this authenticated negative probe.
  const archive = base + '/runtime/' + 'checkpoints/' + 'home-' + '0'.repeat(64) + '.cma';
  for (const method of ['GET', 'PUT']) {
    const response = await fetch(archive, { method, headers: { 'x-cma-runtime-token': token },
      signal: AbortSignal.timeout(3000), redirect: 'error' });
    assert.equal(response.status, 404);
    await response.arrayBuffer();
  }
  const legacyOwner = base + '/runtime/agents/ci-slot/manager-ownership/' + 'legacy';
  const response = await requestHttp(legacyOwner, {}, token);
  assert.equal(response.status, 404);
  await response.arrayBuffer();
}

export async function bootstrapProbe(onStage = () => {}) {
  const completed = [];
  const complete = (check) => { assert.equal(check, bootstrapChecks[completed.length]); completed.push(check); };
  let volume, socketRoot, running;
  const temporaries = [];
  try {
    onStage('bootstrap-native-initialization');
    assert.equal(process.getuid(), 10001);
    const runtime = sha256(readFileSync(executable));
    volume = mkdtempSync('/home/cma/ci-bootstrap-');
    socketRoot = mkdtempSync('/var/lib/cma-runtime/ci-bootstrap-');
    const socket = join(socketRoot, 'assignment.sock');
    const port = await availablePort();
    const base = `http://127.0.0.1:${port}`;
    const freshEnvironment = (podUid) => {
      const temporary = mkdtempSync('/tmp/cma-bootstrap-');
      temporaries.push(temporary);
      assert.deepEqual(readdirSync(temporary), []);
      const environment = waitingEnvironment(podUid, socket, temporary);
      // Probe the setting inherited by a real process in this image.
      const restart = process.env.CHRONO_RUNTIME_AGENT_PROCESS_RESTART_ENABLED;
      assert.equal(restart, 'true');
      environment.CHRONO_RUNTIME_AGENT_PROCESS_RESTART_ENABLED = restart;
      return environment;
    };
    const firstEnvironment = freshEnvironment(`ci-${randomUUID()}`);
    const initialize = spawnSync(executable, ['--initialize-home-tree', volume], {
      env: firstEnvironment, encoding: 'utf8', timeout: 30000, stdio: ['ignore', 'pipe', 'pipe'],
    });
    assert.ok(!initialize.error && !initialize.signal);
    assert.equal(initialize.status, 0);
    for (const name of ['home', 'home/cma', 'home/.codex', 'state', 'transfer', '.cma-home-layout-v2']) {
      const metadata = lstatSync(join(volume, name));
      assert.ok(metadata.isDirectory() && !metadata.isSymbolicLink());
      assert.equal(metadata.uid, 10001);
    }
    assertPublicHomeSeed(join(volume, 'home', 'cma'));
    assert.deepEqual(readdirSync(join(volume, 'state')), []);
    assert.deepEqual(readdirSync(join(volume, 'transfer')), []);
    const request = { version: 1, pod_uid: firstEnvironment.CHRONO_RUNTIME_POD_UID, environment: {
      CHRONO_SANDBOX_ID: 'release-smoke-sandbox', CHRONO_RUNTIME_GENERATION: '1',
      CHRONO_RUNTIME_HOME_IDENTITY: randomBytes(32).toString('base64url'),
      CHRONO_RUNTIME_CONTROL_TOKEN: randomBytes(32).toString('hex'),
      CHRONO_RUNTIME_HOME: join(volume, 'home', 'cma'), CHRONO_RUNTIME_STATE_ROOT: join(volume, 'state'),
      CHRONO_RUNTIME_BIND: `127.0.0.1:${port}`, TMPDIR: join(volume, 'transfer'),
    } };
    complete('bootstrap-native-initialization');
    onStage('bootstrap-waiting-no-listener');
    running = startRuntime(firstEnvironment);
    await waitForAssignment(running, socket, port);
    complete('bootstrap-waiting-no-listener');
    onStage('bootstrap-wrong-pod-refused');
    assignRuntime({ ...request, pod_uid: 'wrong-pod' }, firstEnvironment, false);
    await waitForAssignment(running, socket, port);
    complete('bootstrap-wrong-pod-refused');
    onStage('bootstrap-stdin-assignment');
    const assigned = assignRuntime(request, firstEnvironment);
    complete('bootstrap-stdin-assignment');
    onStage('bootstrap-exact-replay');
    assert.deepEqual(assignRuntime(request, firstEnvironment), assigned);
    complete('bootstrap-exact-replay');
    onStage('bootstrap-conflicting-config-refused');
    assignRuntime({ ...request, environment: { ...request.environment, CHRONO_SANDBOX_ID: 'conflicting-sandbox' } }, firstEnvironment, false);
    assert.deepEqual(assignRuntime(request, firstEnvironment), assigned);
    complete('bootstrap-conflicting-config-refused');
    onStage('bootstrap-http-auth-status');
    const firstRuntime = await authenticatedStatus(running, base, request, { installed: false, credentialed: false });
    complete('bootstrap-http-auth-status');
    complete('bootstrap-contract-negotiated');
    onStage('bootstrap-install-once');
    const secret = randomBytes(32).toString('hex');
    const originalToken = request.environment.CHRONO_RUNTIME_CONTROL_TOKEN;
    const mutation = bootstrapRequest(firstRuntime, secret,
      ['test "$(id -u)" = 10001 && test -z "${CHRONO_SANDBOX_ID+x}"',
        'printf \'installed\\n\' >> "$HOME/ci-bootstrap-install-count"']);
    const issue = async (envelope, token) => {
      const response = await requestHttp(base + bootstrapPath, envelope, token);
      assert.equal(response.status, 200);
      return responseJson(response, [secret, token]);
    };
    const installed = await issue(mutation, originalToken);
    assertInstallReceipt(installed, mutation);
    const marker = () => readFileSync(join(volume, 'home', 'cma', 'ci-bootstrap-install-count'), 'utf8');
    assertInstallReplay(await issue(mutation, originalToken), installed, marker());
    assert.deepEqual(await authenticatedStatus(running, base, request, { installed: true }), firstRuntime);
    complete('bootstrap-install-once');
    onStage('bootstrap-process-stop');
    await stopRuntime(running, true);
    running = null;
    onStage('bootstrap-fresh-process-waiting');
    const secondEnvironment = freshEnvironment(`ci-${randomUUID()}`);
    assert.notEqual(secondEnvironment.TMPDIR, firstEnvironment.TMPDIR);
    running = startRuntime(secondEnvironment);
    await waitForAssignment(running, socket, port);
    complete('bootstrap-fresh-process-waiting');
    onStage('bootstrap-old-assignment-refused');
    assignRuntime(request, secondEnvironment, false);
    await waitForAssignment(running, socket, port);
    complete('bootstrap-old-assignment-refused');
    onStage('bootstrap-retained-installation');
    const resumed = { ...request, pod_uid: secondEnvironment.CHRONO_RUNTIME_POD_UID, environment: {
      ...request.environment, CHRONO_RUNTIME_CONTROL_TOKEN: randomBytes(32).toString('hex'),
    } };
    assignRuntime(resumed, secondEnvironment);
    const newToken = resumed.environment.CHRONO_RUNTIME_CONTROL_TOKEN;
    const replayRuntime = await authenticatedStatus(running, base, resumed,
      { installed: true, credentialed: false }, firstRuntime.boot_id, originalToken);
    assert.equal(marker(), 'installed\n');
    complete('bootstrap-retained-installation');
    onStage('bootstrap-retained-install-replay');
    const takeover = { ...mutation, authority_fence: 2,
      provenance: { ...mutation.provenance, runtime: replayRuntime } };
    assertInstallReplay(await issue(takeover, newToken), installed, marker(), 2);
    complete('bootstrap-retained-install-replay');
    onStage('bootstrap-stale-fence');
    const stale = await requestHttp(base + bootstrapPath, { ...takeover, authority_fence: 1 }, newToken);
    assert.equal(stale.status, 409);
    assert.deepEqual(await responseJson(stale, [secret, newToken]), { code: 'stale_fence', current_fence: 2 });
    assert.equal(marker(), 'installed\n');
    complete('bootstrap-stale-fence');
    onStage('bootstrap-v3-refused');
    await assertRetiredRoutes(base, newToken);
    complete('bootstrap-v3-refused');
    complete('bootstrap-archive-route-absent');
    const stamp = spawnSync(executable, ['--print-build-info'], {
      encoding: 'utf8', timeout: 10000, maxBuffer: 4096, stdio: ['ignore', 'pipe', 'pipe'],
    });
    assert.equal(stamp.status, 0);
    const contract = {
      negotiated: '4', buildInfo: JSON.parse(stamp.stdout), initialBoot: firstRuntime.boot_id,
      replayBoot: replayRuntime.boot_id, homeSha256: sha256(firstRuntime.home_identity),
      operationSha256: sha256(mutation.request.rt_op_id),
      payloadSha256: sha256(JSON.stringify({ ...mutation.request,
        credential: { custody_generation: mutation.request.credential.custody_generation } })),
      receiptSha256: sha256(JSON.stringify(installed.receipt)), originatingFence: 1, authorityFence: 2,
      staleFence: 1, terminalOutcome: 'completed', v3Refused: true, archiveRouteAbsent: true,
    };
    onStage('bootstrap-process-stop');
    await stopRuntime(running, true);
    running = null;
    onStage('bootstrap-complete');
    const proof = { checks: completed, runtime, contract };
    validateBootstrapProof(proof, runtime);
    return proof;
  } finally {
    await stopRuntime(running);
    for (const directory of [volume, socketRoot, ...temporaries].filter(Boolean)) rmSync(directory, { recursive: true, force: true });
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  let stage = bootstrapChecks[0];
  try { process.stdout.write(`${JSON.stringify(await bootstrapProbe((value) => { stage = value; }))}\n`); }
  catch {
    process.stderr.write(`runtime bootstrap probe failed at ${stage}; raw runtime data withheld\n`);
    process.exitCode = 1;
  }
}
