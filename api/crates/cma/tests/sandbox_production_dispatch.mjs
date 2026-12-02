import assert from 'node:assert/strict';
import {execFileSync, spawn} from 'node:child_process';
import {createHash, randomUUID} from 'node:crypto';
import {readFileSync} from 'node:fs';
import {request as httpRequest} from 'node:http';
import {createInterface} from 'node:readline';
import {text} from 'node:stream/consumers';
import {setTimeout as delay} from 'node:timers/promises';
import {pathToFileURL} from 'node:url';

// Run this against a stamped CMA executable and two releases of the same
// disposable provider fixture: node sandbox_production_dispatch.mjs <fixture.json>
// [create-pause|paused-update]. The default exercises explicit Revive and active Update.
// The fixture's OAuth provider must authorize a disposable owner and return
// renewable credentials when CMA exchanges the authorization code.
const trace = 'cma_sandbox_dispatch';
const admissionTrace = 'cma::store::sandbox_admission::retry';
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
  assert(['custody_confirmed', 'undispatched_create_confirmed', 'terminal_applied'].includes(fields.event),
    'unknown dispatch event');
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
  assert(rows.indexOf(custody) < rows.indexOf(terminal), kind + ' applied before custody confirmation');
  return {kind, sandbox_sha256: sandbox, operation_sha256: terminal.operation_sha256,
    op_fence: terminal.op_fence, receiver_epoch: terminal.receiver_epoch,
    runtime_generation: terminal.runtime_generation, authority: custody.event};
}

function parseAdmission(line) {
  if (!line.includes(admissionTrace + ': native prepared admission completed')) return undefined;
  const outcome = line.match(/\boutcome="?(hit|miss_[a-z0-9_]+|replay)"?(?=\s|$)/)?.[1];
  const sandbox = line.match(/\bsandbox_id=([A-Za-z0-9_.:-]+)(?=\s|$)/)?.[1];
  assert(outcome && sandbox, 'prepared admission outcome is missing');
  return {outcome, sandbox_sha256: digest(sandbox)};
}

function matchAdmission(rows, sandbox) {
  const originals = rows.filter(row => row.sandbox_sha256 === sandbox && row.outcome !== 'replay');
  const admission = originals[0];
  if (!admission) return undefined;
  assert(originals.every(row => row.outcome === admission.outcome), 'conflicting Sandbox Create admission outcomes');
  return admission;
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

function start(binary, env, output, args = []) {
  const child = spawn(binary, args, {
    env: {...env, RUST_LOG: `warn,${trace}=debug,${admissionTrace}=info`},
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  const state = {child, exited: false, closed: false, code: null};
  child.once('error', () => {
    state.exited = true;
    output.issues.push(Error('could not launch or signal composed CMA'));
  });
  child.once('exit', () => {state.exited = true;});
  // The ChildProcess close event follows exit and both stdio streams closing.
  child.once('close', code => {
    state.code = code;
    state.closed = true;
  });
  for (const stream of [child.stdout, child.stderr]) {
    createInterface({input: stream, crlfDelay: Infinity})
      .on('error', () => output.issues.push(Error('could not drain CMA output')))
      .on('line', line => {
        try {
          for (const failure of ['Sandbox operation handlers are unregistered',
            'Sandbox lease renewal is unregistered', 'sandbox lifecycle sweep failed',
            'sandbox lifecycle sweep terminated unexpectedly', 'sandbox scheduler drain timed out']) {
            assert(!line.includes(failure), failure);
          }
          const evidence = parseWitness(line);
          if (evidence) output.rows.push(evidence);
          const admission = parseAdmission(line);
          if (admission) output.admissions.push(admission);
        } catch (error) {
          output.issues.push(error);
        }
      });
  }
  return state;
}

async function stop(state) {
  if (!state || state.closed) return;
  if (!state.exited) state.child.kill('SIGTERM');
  try {
    await until(() => state.closed, Boolean, 'CMA shutdown and output drain', 50, 35000);
  } catch (error) {
    if (!state.exited) state.child.kill('SIGKILL');
    state.child.stdout.destroy();
    state.child.stderr.destroy();
    throw error;
  }
}

function assertDispatchHealthy(output) {
  if (output.issues.length) throw output.issues[0];
}

function fixtureEnvironment(initial, updated) {
  for (const env of [initial, updated]) {
    assert.equal(env.CHRONO_AUTH_MODE, 'provider', 'enable the disposable identity provider');
    assert.equal(env.CHRONO_AGENT_MANAGER_REPLICAS_ENABLED, 'true', 'enable replicated CMA');
    assert.match(env.CHRONO_SERVER_BIND, /^127\.0\.0\.1:[0-9]+$/);
    assert.match(env.CHRONO_MONGODB_DATABASE, /^s1_dispatch_[a-z0-9_]+$/);
  }
  for (const key of ['CHRONO_MONGODB_URI', 'CHRONO_MONGODB_DATABASE', 'CHRONO_SERVER_BIND',
    'CHRONO_SERVER_PUBLIC_URL', 'CHRONO_AUTH_ENCRYPTION_KEY', 'CHRONO_NYXID_BASE_URL',
    'CHRONO_NYXID_PUBLIC_URL', 'CHRONO_NYXID_CLIENT_ID', 'CHRONO_NYXID_CLIENT_SECRET']) {
    assert(initial[key] && initial[key] === updated[key], key + ' is missing or changed');
  }
}

function responseCookie(response, prefix) {
  const cookie = (response.headers['set-cookie'] ?? []).map(value => value.split(';', 1)[0])
    .find(value => value.startsWith(prefix));
  assert(cookie, 'CMA did not issue the expected owner login cookie');
  return cookie;
}

async function ownerLogin(send, publicOrigin, env) {
  const login = await send('/auth/login');
  assert.equal(login.status, 303, 'CMA did not start the owner login');
  const loginLocation = login.headers.location;
  assert(loginLocation && URL.canParse(loginLocation), 'CMA did not provide an authorization URL');
  const authorize = new URL(loginLocation);
  const providerOrigins = [env.CHRONO_NYXID_BASE_URL, env.CHRONO_NYXID_PUBLIC_URL]
    .map(value => new URL(value).origin);
  assert(providerOrigins.includes(authorize.origin), 'CMA selected a different identity provider');
  const approved = await fetch(authorize, {redirect: 'manual', signal: AbortSignal.timeout(5000)});
  await approved.body?.cancel();
  assert([302, 303].includes(approved.status), 'fixture provider did not authorize the owner');
  const callbackLocation = approved.headers.get('location');
  assert(callbackLocation && URL.canParse(callbackLocation), 'provider did not supply a callback URL');
  const callback = new URL(callbackLocation);
  const state = authorize.searchParams.get('state');
  assert(callback.origin === publicOrigin.origin && callback.pathname === '/auth/callback'
    && state && callback.searchParams.get('state') === state && callback.searchParams.has('code'),
    'provider returned a different or incomplete owner login callback');
  const session = await send(callback.pathname + callback.search, {
    headers: {Cookie: responseCookie(login, 'cma_login_')},
  });
  assert.equal(session.status, 303, 'CMA did not complete the owner login');
  return responseCookie(session, 'cma_session=');
}

async function sendLoopback(base, publicOrigin, path, {method, headers, body} = {}) {
  // Dispatch to the isolated listener with the canonical Host expected by /auth/login.
  const response = await new Promise((resolve, reject) => {
    const request = httpRequest(base + path, {
      method, signal: AbortSignal.timeout(5000), headers: {Host: publicOrigin.host, ...headers},
    }, resolve);
    request.once('error', reject);
    request.end(body);
  });
  return {status: response.statusCode, headers: response.headers, body: await text(response)};
}

async function run(fixture, scenario = 'active-update') {
  const {binary, sha, initial_environment: initial, updated_environment: updated,
    create_body: createBody, target_version: target} = fixture;
  assert(['active-update', 'create-pause', 'paused-update'].includes(scenario),
    'unknown production dispatch scenario');
  assert(/^[a-f0-9]{40}$/.test(sha));
  fixtureEnvironment(initial, updated);
  const stamp = JSON.parse(execFileSync(binary, ['--print-build-info'], {
    encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'],
  }));
  assert.equal(stamp.source_sha, sha, 'CMA executable candidate differs');
  assert(typeof target === 'string' && target.length > 0, 'image target required');
  const base = 'http://' + initial.CHRONO_SERVER_BIND;
  const publicOrigin = new URL(initial.CHRONO_SERVER_PUBLIC_URL);
  const output = {rows: [], issues: [], admissions: []};
  const operations = [];
  let serving;
  let ownerCookie;
  let sandboxPath;
  let sandboxHash;
  let admission;

  function send(path, options = {}) {
    assert(!serving.exited, 'composed CMA exited');
    return sendLoopback(base, publicOrigin, path, options);
  }

  async function request(path, status, method = 'GET', body) {
    const response = await send(path, {
      method,
      headers: {'Idempotency-Key': randomUUID(), 'Content-Type': 'application/json',
        Origin: publicOrigin.origin, ...(ownerCookie && {Cookie: ownerCookie})},
      ...(body === undefined ? {} : {body: JSON.stringify(body)}),
    });
    assert.equal(response.status, status, method + ' returned unexpected status');
    return JSON.parse(response.body);
  }

  async function ready() {
    await until(async () => {
      assert(!serving.exited, 'composed CMA exited before readiness');
      assertDispatchHealthy(output);
      return fetch(base + '/readyz', {signal: AbortSignal.timeout(2000)})
        .then(response => response.status === 200, () => false);
    }, Boolean, 'serving generation');
    assert.equal((await request('/api/v1/build-info', 200)).source_sha, sha,
      'serving generation candidate differs');
  }

  try {
    serving = start(binary, initial, output);
    await ready();
    ownerCookie = await ownerLogin(send, publicOrigin, initial);
    const admitted = await request('/api/v1/agents', 202, 'POST',
      {...createBody, name: 's1-dispatch-' + randomUUID()});
    assert(typeof admitted.id === 'string' && admitted.id.length > 0);
    const operationPath = '/api/v1/agent-lifecycle/' + encodeURIComponent(admitted.id);
    const created = await until(async () => {
      const operation = await request(operationPath, 200);
      assert.equal(operation.id, admitted.id);
      assert(!['failed', 'waiting_for_connection'].includes(operation.status));
      return operation;
    }, row => row.status === 'succeeded' && row.agent_id, 'Sandbox creation');
    const agentPath = '/api/v1/agents/' + encodeURIComponent(created.agent_id);
    const agent = await request(agentPath, 200);
    assert(typeof agent.sandbox?.id === 'string' && agent.sandbox.id.length > 0);
    sandboxPath = '/api/v1/sandboxes/' + encodeURIComponent(agent.sandbox.id);
    sandboxHash = digest(agent.sandbox.id);
    const witness = kind => until(() => {
      assert(!serving.exited, 'composed CMA exited during dispatch');
      assertDispatchHealthy(output);
      return matchOperation(output.rows, kind, sandboxHash);
    }, Boolean, kind + ' with matching receiver custody');
    const status = expected => until(() => request(sandboxPath, 200),
      detail => detail.sandbox?.status === expected, expected);
    admission = await until(() => {
      assert(!serving.exited, 'composed CMA exited while waiting for Create admission');
      assertDispatchHealthy(output);
      return matchAdmission(output.admissions, sandboxHash);
    }, Boolean, 'Sandbox Create admission outcome');
    const createKind = admission.outcome === 'hit' ? 'ClaimPreparedSandbox' : 'ProvisionSandbox';
    operations.push(await witness(createKind));
    const original = await status('active');
    const originalImage = original.sandbox.runtime_update?.current_version;
    assert(typeof originalImage === 'string' && originalImage.length > 0);
    await request(sandboxPath + '/pause', 202, 'POST');
    await status('paused');
    operations.push(await witness('PauseSandbox'));
    if (scenario !== 'create-pause') {
      const updateWhilePaused = scenario === 'paused-update';
      if (!updateWhilePaused) {
        await request(sandboxPath + '/revive', 202, 'POST');
        await status('active');
        operations.push(await witness('ReviveSandbox'));
      }

      await stop(serving);
      assertDispatchHealthy(output);
      assert.equal(serving.code, 0, 'initial CMA generation failed to shut down cleanly');
      serving = start(binary, updated, output);
      await ready();
      const selected = (await status(updateWhilePaused ? 'paused' : 'active')).sandbox.runtime_update;
      assert.equal(selected?.latest_version, target, 'qualified image target changed');
      assert.equal(selected?.current_version, originalImage, 'retained image changed before Update');
      assert(selected?.can_update === true && selected?.current_version !== target,
        'fixture must select a different qualified image');
      await request(sandboxPath + '/runtime-update', 202, 'POST', {target_version: target});
      if (updateWhilePaused) operations.push(await witness('ReviveSandbox'));
      await until(() => request(sandboxPath, 200), detail => {
        assert.notEqual(detail.sandbox.runtime_update?.state, 'failed');
        return detail.sandbox.status === 'active'
          && detail.sandbox.runtime_update?.state === 'up_to_date'
          && detail.sandbox.runtime_update?.current_version === target;
      }, 'Image Update');
      operations.push(await witness('UpdateSandboxImage'));
    }
  } finally {
    try {
      if (sandboxPath && !serving?.exited) await request(sandboxPath, 202, 'DELETE');
    } finally {
      await stop(serving);
      console.log(JSON.stringify({sandbox_admissions: output.admissions}));
      assertDispatchHealthy(output);
    }
  }
  assert.equal(serving.code, 0, 'final CMA generation failed to shut down cleanly');
  assert.deepEqual(matchAdmission(output.admissions, sandboxHash), admission);
  for (const operation of operations) {
    assert.deepEqual(matchOperation(output.rows, operation.kind, sandboxHash), operation);
  }
  assert.equal(new Set(operations.map(row => row.operation_sha256)).size, operations.length);
  assert(operations.every((row, index) => index === 0 || row.op_fence > operations[index - 1].op_fence),
    'successive requests did not advance the Sandbox fence');
  console.log(JSON.stringify({candidate: sha, replicated: true, scenario, admission, operations}));
}

async function testWitness() {
  const {test} = await import('node:test');
  test('distinguishes a replay from a definitive admission for the same Sandbox', () => {
    const row = (outcome, sandbox) => parseAdmission(admissionTrace
      + `: native prepared admission completed outcome="${outcome}" sandbox_id=${sandbox}`);
    const sandbox = 'fixture-sandbox';
    const hash = digest(sandbox);
    const replay = row('replay', sandbox);
    const cold = row('miss_no_ready_capacity', sandbox);
    assert.equal(replay.outcome, 'replay');
    assert.equal(matchAdmission([replay, row('hit', 'another-sandbox')], hash), undefined);
    assert.deepEqual(matchAdmission([replay, cold, replay], hash), cold);
    assert.throws(() => matchAdmission([cold, row('hit', sandbox)], hash), /conflicting Sandbox Create/);
  });
  test('requires the accepted receiver for a cold Create terminal', () => {
    const admission = parseAdmission(admissionTrace + ': native prepared admission completed '
      + 'outcome="miss_no_candidate" sandbox_id=fixture-sandbox');
    assert.equal(admission.outcome, 'miss_no_candidate');
    const identity = {kind: 'ProvisionSandbox', sandbox_sha256: admission.sandbox_sha256,
      operation_sha256: digest('fixture-operation'), op_fence: 1, receiver_epoch: 1, runtime_generation: 1};
    const allocation = {...identity, event: 'undispatched_create_confirmed'};
    const receiver = {...identity, event: 'custody_confirmed'};
    const terminal = {...identity, event: 'terminal_applied'};
    const match = rows => matchOperation(rows, identity.kind, identity.sandbox_sha256);
    assert.equal(match([allocation, terminal]), undefined);
    assert.equal(match([allocation, {...receiver, op_fence: 2}, terminal]), undefined);
    assert.equal(match([allocation, receiver, terminal]).authority, receiver.event);
    assert.throws(() => match([allocation, terminal, receiver]), /applied before custody confirmation/);
  });
  const identity = 'kind=PauseSandbox sandbox_sha256=' + digest('fixture-sandbox')
    + ' operation_sha256=' + digest('fixture-operation')
    + ' op_fence=1 receiver_epoch=1 runtime_generation=1';
  const witnessLine = event => trace + ': Sandbox operation dispatch event=' + event + ' ' + identity;
  const ready = witnessLine('custody_confirmed');
  const dispatchError = 'Sandbox operation handlers are unregistered';
  const launch = (output, stream, finalLine) => start(process.execPath, {}, output, ['-e', `
    const keepalive = setInterval(() => {}, 1000);
    process.on('SIGTERM', () => {
      clearInterval(keepalive);
      if (process.argv[3]) process[process.argv[2]].write(process.argv[3]);
    });
    console.log(process.argv[1]);
  `, ready, stream, finalLine]);
  async function collect(output, stream, finalLine, count) {
    const child = launch(output, stream, finalLine);
    try {
      await until(() => output.rows.length, length => length >= count, 'fixture child ready', 10, 5000);
    } finally {
      await stop(child);
    }
    assert.equal(child.code, 0);
  }

  for (const stream of ['stdout', 'stderr']) {
    for (const generation of [1, 2]) {
      test(`retains the last ${stream} dispatch error from generation ${generation}`, async () => {
        const output = {rows: [], issues: [], admissions: []};
        await collect(output, stream, generation === 1 ? dispatchError : '', 1);
        await collect(output, stream, generation === 2 ? dispatchError : '', 2);
        assert.throws(() => assertDispatchHealthy(output), /handlers are unregistered/);
      });
    }
  }
  test('rejects a duplicate terminal delivered during shutdown', async () => {
    const output = {rows: [], issues: [], admissions: []};
    const terminal = witnessLine('terminal_applied');
    await collect(output, 'stdout', terminal, 1);
    assert(matchOperation(output.rows, 'PauseSandbox', digest('fixture-sandbox')));
    await collect(output, 'stdout', terminal, 3);
    assert.throws(() => matchOperation(output.rows, 'PauseSandbox', digest('fixture-sandbox')),
      /applied more than once/);
  });
  test('uses the canonical CMA host and preserves the provider login binding', async () => {
    const {once} = await import('node:events');
    const {createServer} = await import('node:http');
    const publicOrigin = new URL('https://cma.example');
    const callback = '/auth/callback?state=fixture-state&code=fixture-code';
    const seen = [];
    const provider = createServer((request, response) => {
      seen.push(request.url);
      response.writeHead(302, {Location: publicOrigin.origin + callback}).end();
    }).listen(0, '127.0.0.1');
    await once(provider, 'listening');
    const providerOrigin = 'http://127.0.0.1:' + provider.address().port;
    const cma = createServer((request, response) => {
      seen.push([request.headers.host, request.url, request.headers.cookie]);
      if (request.url === '/auth/login') {
        response.writeHead(303, {Location: providerOrigin + '/authorize?state=fixture-state',
          'Set-Cookie': 'cma_login_fixture=binding; HttpOnly; Secure'}).end();
      } else {
        response.writeHead(303, {Location: '/', 'Set-Cookie': [
          'cma_login_fixture=; Max-Age=0', 'cma_session=fixture-owner; HttpOnly; Secure',
        ]}).end();
      }
    }).listen(0, '127.0.0.1');
    try {
      await once(cma, 'listening');
      const base = 'http://127.0.0.1:' + cma.address().port;
      const send = (path, options) => sendLoopback(base, publicOrigin, path, options);
      const cookie = await ownerLogin(send, publicOrigin, {
        CHRONO_NYXID_BASE_URL: providerOrigin, CHRONO_NYXID_PUBLIC_URL: 'https://provider.example',
      });
      assert.equal(cookie, 'cma_session=fixture-owner');
      assert.deepEqual(seen, [
        ['cma.example', '/auth/login', undefined],
        '/authorize?state=fixture-state',
        ['cma.example', callback, 'cma_login_fixture=binding'],
      ]);
    } finally {
      await Promise.all([cma, provider].map(server => new Promise(resolve => server.close(resolve))));
    }
  });
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const config = process.argv[2];
  assert(config, 'provide the isolated CMA fixture configuration');
  if (config === '--self-test') {
    await testWitness();
  } else {
    await run(JSON.parse(readFileSync(config, 'utf8')), process.argv[3]);
  }
}
