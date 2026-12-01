import assert from 'node:assert/strict';
import {execFileSync, spawn} from 'node:child_process';
import {createHash, randomUUID} from 'node:crypto';
import {readFileSync} from 'node:fs';
import {createInterface} from 'node:readline';
import {setTimeout as delay} from 'node:timers/promises';
import {pathToFileURL} from 'node:url';

// Run this against a stamped CMA executable and two releases of the same
// disposable provider fixture: node sandbox_production_dispatch.mjs <fixture.json>.
const trace = 'cma_sandbox_dispatch';
const digest = value => createHash('sha256').update(value).digest('hex');
const hexSha = /^[a-f0-9]{64}$/;

export function parseWitness(line) {
  if (!line.includes(trace + ': Sandbox operation dispatch')) return undefined;
  const fields = Object.fromEntries(
    [...line.matchAll(/\b(event|kind|sandbox_sha256|operation_sha256|op_fence|receiver_epoch|runtime_generation)=("[^"]+"|\S+)/g)]
      .map(([, key, value]) => [key, value.replaceAll('"', '')]),
  );
  for (const key of ['op_fence', 'receiver_epoch', 'runtime_generation']) {
    fields[key] = Number(fields[key]);
    assert(Number.isSafeInteger(fields[key]) && fields[key] > 0, 'invalid dispatch authority');
  }
  assert(hexSha.test(fields.sandbox_sha256) && hexSha.test(fields.operation_sha256),
    'dispatch identity is missing');
  assert(['custody_confirmed', 'terminal_applied'].includes(fields.event), 'unknown dispatch event');
  return fields;
}

export function matchOperation(rows, kind, sandbox) {
  const scoped = rows.filter(row => row.kind === kind && row.sandbox_sha256 === sandbox);
  const terminals = scoped.filter(row => row.event === 'terminal_applied');
  if (!terminals.length) return undefined;
  assert.equal(terminals.length, 1, kind + ' applied more than once');
  const terminal = terminals[0];
  const custody = scoped.find(row => row.event === 'custody_confirmed'
    && row.operation_sha256 === terminal.operation_sha256
    && row.op_fence === terminal.op_fence
    && row.receiver_epoch === terminal.receiver_epoch
    && row.runtime_generation === terminal.runtime_generation);
  if (!custody) return undefined;
  assert(rows.indexOf(custody) < rows.indexOf(terminal), kind + ' applied before receiver custody');
  return {kind, sandbox_sha256: sandbox, operation_sha256: terminal.operation_sha256,
    op_fence: terminal.op_fence, receiver_epoch: terminal.receiver_epoch,
    runtime_generation: terminal.runtime_generation};
}

async function until(read, accepted, label, interval = 250, timeout = 180000) {
  const deadline = Date.now() + timeout;
  do {
    const value = await read();
    if (accepted(value)) return value;
    await delay(interval);
  } while (Date.now() < deadline);
  throw Error(label + ' did not complete');
}

function start(binary, env, rows) {
  const child = spawn(binary, [], {
    env: {...env, RUST_LOG: 'warn,' + trace + '=debug'},
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  const state = {child, exited: false, issues: []};
  child.once('error', () => {state.exited = true;});
  child.once('exit', () => {state.exited = true;});
  for (const stream of [child.stdout, child.stderr]) {
    createInterface({input: stream}).on('line', line => {
      try {
        assert(!line.includes('Sandbox operation handlers are unregistered'),
          'the serving Sandbox scheduler has no operation handlers');
        const evidence = parseWitness(line);
        if (evidence) rows.push(evidence);
      } catch (error) {
        state.issues.push(error);
      }
    });
  }
  return state;
}

async function stop(state) {
  if (!state || state.exited) return;
  state.child.kill('SIGTERM');
  try {
    await until(() => state.exited, Boolean, 'CMA shutdown', 100, 35000);
  } catch (error) {
    state.child.kill('SIGKILL');
    throw error;
  }
}

function fixtureEnvironment(initial, updated) {
  for (const env of [initial, updated]) {
    assert.equal(env.CHRONO_AUTH_MODE, 'trusted', 'use the dedicated test owner');
    assert.match(env.CHRONO_SERVER_BIND, /^127\.0\.0\.1:[0-9]+$/);
    assert.match(env.CHRONO_MONGODB_DATABASE, /^s1_dispatch_[a-z0-9_]+$/);
  }
  for (const key of ['CHRONO_MONGODB_URI', 'CHRONO_MONGODB_DATABASE',
    'CHRONO_TRUSTED_SUBJECT', 'CHRONO_SERVER_BIND']) {
    assert(initial[key] && initial[key] === updated[key], 'fixture identity changed');
  }
}

async function run(fixture) {
  const {binary, sha, initial_environment: initial, updated_environment: updated,
    create_body: createBody, target_version: target} = fixture;
  assert(/^[a-f0-9]{40}$/.test(sha));
  fixtureEnvironment(initial, updated);
  const stamp = JSON.parse(execFileSync(binary, ['--print-build-info'], {
    encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'],
  }));
  assert.equal(stamp.source_sha, sha, 'CMA executable candidate differs');
  assert(typeof target === 'string' && target.length > 0, 'image target required');
  const base = 'http://' + initial.CHRONO_SERVER_BIND;
  const rows = [];
  const operations = [];
  let process;
  let sandboxPath;
  const headers = () => ({'Idempotency-Key': randomUUID(), 'Content-Type': 'application/json'});

  async function request(path, status, method = 'GET', body) {
    assert(!process.exited, 'composed CMA exited');
    if (process.issues.length) throw process.issues[0];
    const response = await fetch(base + path, {
      method, headers: headers(), signal: AbortSignal.timeout(5000),
      ...(body === undefined ? {} : {body: JSON.stringify(body)}),
    });
    assert.equal(response.status, status, method + ' returned unexpected status');
    return response.json();
  }

  async function ready() {
    await until(async () => {
      assert(!process.exited, 'composed CMA exited before readiness');
      return fetch(base + '/readyz', {signal: AbortSignal.timeout(2000)})
        .then(response => response.status === 200, () => false);
    }, Boolean, 'serving generation');
    assert.equal((await request('/api/v1/build-info', 200)).source_sha, sha,
      'serving generation candidate differs');
  }

  try {
    process = start(binary, initial, rows);
    await ready();
    const admitted = await request('/api/v1/agents', 202, 'POST',
      {...createBody, name: 's1-dispatch-' + randomUUID()});
    assert(typeof admitted.id === 'string' && admitted.id.length > 0);
    const operationPath = '/api/v1/agent-lifecycle/' + encodeURIComponent(admitted.id);
    const created = await until(async () => {
      const operation = await request(operationPath, 200);
      assert.equal(operation.id, admitted.id);
      assert(!['failed', 'waiting_for_connection'].includes(operation.status));
      return operation;
    }, row => row.status === 'succeeded' && row.agent_id, 'prepared creation');
    const agentPath = '/api/v1/agents/' + encodeURIComponent(created.agent_id);
    const agent = await request(agentPath, 200);
    assert(typeof agent.sandbox?.id === 'string' && agent.sandbox.id.length > 0);
    sandboxPath = '/api/v1/sandboxes/' + encodeURIComponent(agent.sandbox.id);
    const sandboxHash = digest(agent.sandbox.id);
    const witness = kind => until(() => {
      assert(!process.exited, 'composed CMA exited during dispatch');
      if (process.issues.length) throw process.issues[0];
      return matchOperation(rows, kind, sandboxHash);
    }, Boolean, kind + ' with matching receiver custody');
    const status = expected => until(() => request(sandboxPath, 200),
      detail => detail.sandbox?.status === expected, expected);
    operations.push(await witness('ClaimPreparedSandbox'));
    const original = await status('active');
    const originalImage = original.sandbox.runtime_update?.current_version;
    assert(typeof originalImage === 'string' && originalImage.length > 0);
    await request(sandboxPath + '/pause', 202, 'POST');
    await status('paused');
    operations.push(await witness('PauseSandbox'));
    await request(sandboxPath + '/revive', 202, 'POST');
    await status('active');
    operations.push(await witness('ReviveSandbox'));

    await stop(process);
    process = start(binary, updated, rows);
    await ready();
    const selected = (await status('active')).sandbox.runtime_update;
    assert.equal(selected?.latest_version, target, 'qualified image target changed');
    assert.equal(selected?.current_version, originalImage,
      'Revive changed the original image');
    assert(selected?.can_update === true && selected?.current_version !== target,
      'fixture must select a different qualified image');
    await request(sandboxPath + '/runtime-update', 202, 'POST', {target_version: target});
    await until(() => request(sandboxPath, 200), detail => {
      assert.notEqual(detail.sandbox.runtime_update?.state, 'failed');
      return detail.sandbox.status === 'active'
        && detail.sandbox.runtime_update?.state === 'up_to_date'
        && detail.sandbox.runtime_update?.current_version === target;
    }, 'Image Update');
    operations.push(await witness('UpdateSandboxImage'));
    for (const operation of operations) {
      assert.deepEqual(matchOperation(rows, operation.kind, sandboxHash), operation);
    }
    assert.equal(new Set(operations.map(row => row.operation_sha256)).size, operations.length);
    assert(operations.every((row, index) => index === 0 || row.op_fence > operations[index - 1].op_fence),
      'successive requests did not advance the Sandbox fence');
  } finally {
    try {
      if (sandboxPath && process && !process.exited) await request(sandboxPath, 202, 'DELETE');
    } finally {
      await stop(process);
    }
  }
  console.log(JSON.stringify({candidate: sha, operations}));
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const config = process.argv[2];
  assert(config, 'provide the isolated CMA fixture configuration');
  await run(JSON.parse(readFileSync(config, 'utf8')));
}
