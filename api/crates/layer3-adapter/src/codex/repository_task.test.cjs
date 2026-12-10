const assert = require('node:assert/strict');
const { spawn, execFileSync } = require('node:child_process');
const { createHash } = require('node:crypto');
const { existsSync, mkdtempSync, mkdirSync, readFileSync, writeFileSync, rmSync, symlinkSync } = require('node:fs');
const { createServer } = require('node:http');
const { tmpdir } = require('node:os');
const { join } = require('node:path');
const { setTimeout: delay } = require('node:timers/promises');
const { test } = require('node:test');
const { processRpc, stop } = require('./native_tools_fixture.cjs');
const { commandPlan, operationId, supervisorFixture } = require('./supervisor_fixture.cjs');

function prepareRequest(identity, name) {
  return { rt_op_id: operationId('initialize-' + identity),
    workspace: { workspace_id: identity, name, clone_depth: 50,
      source: { type: 'repository_snapshot', url: 'https://github.com/example/project', reference: 'proof/fixed' } },
    setup: commandPlan };
}

test('candidate runtime pins repository ref and native first task reads that checkout after recovery', {
  timeout: 120000,
  skip: !process.env.CMA_RUNTIME_TEST_BINARY || !process.env.CMA_CODEX_TEST_BINARY || !process.env.CMA_ACP_TEST_BRIDGE,
}, async () => {
  assert.match(execFileSync(process.env.CMA_CODEX_TEST_BINARY, ['--version'], { encoding: 'utf8' }).trim(), /^codex-cli 0\.(147|165)\.0$/);
  assert.match(createHash('sha256').update(readFileSync(process.env.CMA_ACP_TEST_BRIDGE)).digest('hex'), /^[a-f0-9]{64}$/);
  const directory = mkdtempSync(join(tmpdir(), 'cma-repository-task-'));
  const source = join(directory, 'source');
  const home = join(directory, 'home');
  const agentHome = join(directory, 'agent-home');
  for (const path of [source, home, agentHome]) mkdirSync(path);
  const git = (...args) => execFileSync('git', args, { cwd: source, encoding: 'utf8' }).trim();
  git('init', '-b', 'proof/fixed');
  git('config', 'user.name', 'Repository proof');
  git('config', 'user.email', 'proof@example.test');
  writeFileSync(join(source, 'proof.txt'), 'FIXED_SOURCE_04\n');
  git('add', 'proof.txt');
  git('commit', '-m', 'fixed source');
  const sourceCommit = git('rev-parse', 'HEAD');
  const archive = execFileSync('git', ['archive', '--format=zip', '--prefix=source/', sourceCommit], { cwd: source });
  writeFileSync(join(source, 'proof.txt'), 'MOVED_REF_04\n');
  git('commit', '-am', 'move ref');
  const movedCommit = git('rev-parse', 'HEAD');
  assert.notEqual(movedCommit, sourceCommit);
  symlinkSync('../../existing.txt', join(source, 'escape'));
  git('add', 'escape');
  git('commit', '-m', 'unsafe link fixture');
  const unsafeCommit = git('rev-parse', 'HEAD');
  const unsafeArchive = execFileSync('git', ['archive', '--format=zip', '--prefix=source/', unsafeCommit], { cwd: source });
  writeFileSync(join(home, 'existing.txt'), 'PRESERVE_EXISTING_04');
  let resolutions = 0;
  let archives = 0;
  let modelRound = 0;
  let boundaryError;
  let checkoutCommit;
  let sourceBehavior = 'ready';
  const sourceRequests = [];
  let partialArchiveRequested = false;
  const task = 'Read proof.txt and HEAD, then write first-task.txt with TASK_EXECUTED_04.';
  const server = createServer(async (request, response) => {
    try {
      const url = new URL(request.url, 'http://localhost');
      if (url.pathname.startsWith('/api/v1/proxy/s/api-github/')) {
        assert.equal(request.headers.authorization, 'Bearer repository-proof-local');
        sourceRequests.push(url.pathname.split('/repos/example/project')[1]);
        if (sourceBehavior === 'inaccessible') { response.writeHead(404).end(); return; }
        if (url.pathname.endsWith('/repos/example/project')) {
          response.setHeader('content-type', 'application/json');
          response.end(JSON.stringify({ default_branch: 'proof/fixed' }));
          return;
        }
        if (url.pathname.endsWith('/commits')) {
          if (sourceBehavior === 'missing-ref') { response.writeHead(404).end(); return; }
          assert.equal(url.searchParams.get('sha'), 'proof/fixed');
          resolutions += 1;
          response.setHeader('content-type', 'application/json');
          response.end(JSON.stringify([{ sha: sourceBehavior === 'unsafe' ? unsafeCommit : sourceBehavior === 'partial' || resolutions === 1 ? sourceCommit : movedCommit }]));
        } else if (url.pathname.endsWith('/zipball/' + unsafeCommit)) {
          response.setHeader('content-type', 'application/zip');
          response.end(unsafeArchive);
        } else if (url.pathname.endsWith('/zipball/' + sourceCommit)) {
          if (sourceBehavior === 'partial' && !partialArchiveRequested) { partialArchiveRequested = true; return; }
          archives += 1;
          response.setHeader('content-type', 'application/zip');
          response.end(archive);
        } else { response.writeHead(404).end(); }
        return;
      }
      assert.equal(url.pathname, '/v1/responses');
      let text = '';
      for await (const chunk of request) text += chunk;
      const body = JSON.parse(text);
      const declared = body.tools ?? body.input.filter((item) => item.type === 'additional_tools').flatMap((item) => item.tools);
      let output;
      if (modelRound === 0) {
        assert(JSON.stringify(body.input).includes(task));
        const execution = declared.find((tool) => tool.name === 'functions')?.tools?.find((tool) => tool.name === 'exec');
        const command = { cmd: 'cat proof.txt; git rev-parse HEAD; printf TASK_EXECUTED_04 > first-task.txt' };
        if (execution) {
          const metadata = JSON.parse(body.client_metadata['x-codex-turn-metadata']);
          if (metadata.code_mode_tool_names) assert(Object.hasOwn(metadata.code_mode_tool_names, 'exec_command'));
        } else assert(declared.some((tool) => tool.name === 'exec_command'));
        output = [{ id: 'fc_repository_read', call_id: 'call_repository_read', status: 'completed',
          ...(execution ? { type: 'custom_tool_call', namespace: 'functions', name: 'exec', input: "const entry = ALL_TOOLS.find(t => t.name === 'exec_command'); if (!entry) throw new Error('Missing native command tool'); text(await tools[entry.name](" + JSON.stringify(command) + '));' }
            : { type: 'function_call', name: 'exec_command', arguments: JSON.stringify(command) }) }];
      } else {
        const results = body.input.filter((item) => ['function_call_output', 'custom_tool_call_output'].includes(item.type));
        assert(JSON.stringify(results).includes('FIXED_SOURCE_04'), JSON.stringify(results));
        assert(JSON.stringify(results).includes(checkoutCommit), JSON.stringify(results));
        output = [{ type: 'message', id: 'msg_repository_done', role: 'assistant', status: 'completed',
          content: [{ type: 'output_text', text: 'Read fixed checkout and executed first task.', annotations: [] }] }];
      }
      modelRound += 1;
      response.writeHead(200, { 'content-type': 'text/event-stream' });
      const send = (event) => response.write('data: ' + JSON.stringify(event) + '\n\n');
      send({ type: 'response.created', response: { id: 'resp_repo_' + modelRound, status: 'in_progress', output: [] } });
      for (const [index, item] of output.entries()) {
        send({ type: 'response.output_item.added', output_index: index, item });
        send({ type: 'response.output_item.done', output_index: index, item });
      }
      send({ type: 'response.completed', response: { id: 'resp_repo_' + modelRound, status: 'completed', output,
        usage: { input_tokens: 1, output_tokens: 1, total_tokens: 2 } } });
      response.end();
    } catch (error) {
      boundaryError ??= error;
      if (!response.headersSent) response.writeHead(500);
      response.end();
    }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const origin = 'http://127.0.0.1:' + server.address().port;
  const controlOrigin = 'http://127.0.0.1:19404';
  let runtime;
  let bridge;
  const supervisor = supervisorFixture(controlOrigin, 'repository-proof');
  const initialize = (request, originFence, status = 200) =>
    supervisor.post('/runtime/workspaces/initialize', supervisor.envelope(request, { origin: originFence }), status);
  async function start(first = false) {
    runtime = spawn(process.env.CMA_RUNTIME_TEST_BINARY, [], { detached: true, stdio: 'ignore',
      env: { PATH: process.env.PATH, TMPDIR: directory, CHRONO_RUNTIME_HOME: home,
        CHRONO_RUNTIME_STATE_ROOT: join(directory, 'state'), CHRONO_SANDBOX_ID: 'repository-proof',
        CHRONO_RUNTIME_HOME_IDENTITY: supervisor.homeIdentity, CHRONO_RUNTIME_GENERATION: '1', CHRONO_RUNTIME_BIND: '127.0.0.1:19404',
        CHRONO_PLATFORM_BASE_URL: origin, CHRONO_PLATFORM_PROXY_BIND: '127.0.0.1:19405',
        CHRONO_SANDBOX_REACHES: 'api-github' } });
    await supervisor.ready();
    if (first) await supervisor.bootstrap('repository-proof-local');
    else await supervisor.restore('repository-proof-local');
  }
  try {
    await start(true);
    const request = prepareRequest('wks_fixed', 'repository');
    const { receipt: prepared } = await initialize(request, 1);
    assert.equal(prepared.rt_op_id, request.rt_op_id);
    assert.equal(prepared.workspace.source_commit, sourceCommit);
    checkoutCommit = prepared.workspace.resolved_commit;
    assert.match(checkoutCommit, /^[a-f0-9]{40}$/);
    await stop(runtime);
    await start();
    assert.deepEqual((await initialize(request, 1)).receipt, prepared);
    assert.equal(resolutions, 1);
    assert.equal(archives, 1);
    assert.equal(readFileSync(join(home, 'existing.txt'), 'utf8'), 'PRESERVE_EXISTING_04');
    const discarded = async (request, originFence, cause) => {
      // No setup starts before its checkpoint, so a source refused before the
      // checkpoint is discarded at once; no writer has to be joined first.
      const refusal = await initialize(request, originFence, 422);
      assert.equal(refusal.code, 'workspace_initialize_discarded', JSON.stringify(refusal));
      assert.equal(refusal.rt_op_id, request.rt_op_id);
      assert.equal(refusal.reason.split(':')[0], cause, JSON.stringify(refusal));
      return refusal;
    };
    const conflict = await initialize(prepareRequest('wks_other', 'repository'), 2, 503);
    assert.equal(conflict.code, 'workspace_cleanup_unconfirmed');
    assert.equal(conflict.retryable, true);
    assert.equal(readFileSync(join(home, 'repository/proof.txt'), 'utf8'), 'FIXED_SOURCE_04\n');
    const config = ['model = "gpt-5.6-sol"', 'model_provider = "proof"',
      'web_search = "disabled"', 'approval_policy = "never"', 'sandbox_mode = "danger-full-access"',
      '[model_providers.proof]', 'name = "Repository proof"', 'base_url = "' + origin + '/v1"',
      'wire_api = "responses"', 'requires_openai_auth = false'].join('\n');
    const slot = 'wt-1';
    const slotHome = join(home, '.cma/agents', slot, 'home');
    const open = { rt_op_id: operationId('open-' + slot),
      resources: { agent_id: slot, worktree: { workspace: 'repository', name: slot }, base: checkoutCommit,
        files: [{ path: 'config.toml', bytes: [...Buffer.from(config)] }] },
      launch: { program: process.env.CMA_ACP_TEST_BRIDGE,
        env: { CODEX_HOME: slotHome, CODEX_PATH: process.env.CMA_CODEX_TEST_BINARY } } };
    const { receipt: opened } = await supervisor.post('/runtime/agents/open-complete',
      supervisor.envelope(open, { workspaceId: 'wks_fixed' }));
    assert.equal(opened.rt_op_id, open.rt_op_id);
    // PrepareAgentResources adopts a previously opened slot and its seeded conversation.
    const adoption = { rt_op_id: operationId('adopt-' + slot),
      resources: open.resources, launch: open.launch, conversation_id: opened.conversation_id,
      credential: { value: 'repository-proof-local', custody_generation: 2 } };
    const adopted = await supervisor.post('/runtime/control', { t: 'prepare_agent_resources_v4',
      d: supervisor.envelope(adoption, { workspaceId: 'wks_fixed' }) });
    assert.equal(adopted.t, 'prepare_agent_resources_v4');
    const { receipt } = adopted.d;
    assert.equal(receipt.rt_op_id, adoption.rt_op_id);
    assert.equal(receipt.conversation_id, opened.conversation_id);
    assert.deepEqual(receipt.resources, opened.resources);
    assert.equal(receipt.resources.base_commit, checkoutCommit);
    const cwd = receipt.resources.worktree_path;
    writeFileSync(join(agentHome, 'config.toml'), config);
    bridge = processRpc(process.execPath, [process.env.CMA_ACP_TEST_BRIDGE], { cwd,
      env: { PATH: process.env.PATH, CODEX_HOME: agentHome, CODEX_PATH: process.env.CMA_CODEX_TEST_BINARY } });
    await bridge.call('initialize', { protocolVersion: 1, clientCapabilities: {} });
    const conversation = await bridge.call('session/new', { cwd, mcpServers: [] });
    await bridge.call('session/set_mode', { sessionId: conversation.sessionId, modeId: 'agent-full-access' });
    await bridge.call('session/prompt', { sessionId: conversation.sessionId, prompt: [{ type: 'text', text: task }] });
    if (boundaryError) throw boundaryError;
    assert.equal(readFileSync(join(cwd, 'first-task.txt'), 'utf8'), 'TASK_EXECUTED_04');
    assert.equal(readFileSync(join(cwd, 'proof.txt'), 'utf8'), 'FIXED_SOURCE_04\n');
    assert.equal(execFileSync('git', ['rev-parse', 'HEAD'], { cwd, encoding: 'utf8' }).trim(), checkoutCommit);
    assert.equal(readFileSync(join(home, 'existing.txt'), 'utf8'), 'PRESERVE_EXISTING_04');
    assert.equal(modelRound, 2);
    console.log(JSON.stringify({ sourceCommit, checkoutCommit, movedCommit, resolutions, archives, firstTaskExecuted: true }));
    for (const [behavior, cause, calls] of [
      ['inaccessible', 'repository_unavailable', ['']],
      ['missing-ref', 'repository_ref_not_found', ['', '/commits']],
      ['unsafe', 'repository_source_invalid', ['', '/commits', '/zipball/' + unsafeCommit]],
    ]) {
      sourceBehavior = behavior;
      const identity = 'wks_' + behavior.replaceAll('-', '_');
      const rejectedRequest = prepareRequest(identity, identity);
      const before = sourceRequests.length;
      const refusal = await discarded(rejectedRequest, 2, cause);
      assert.deepEqual(sourceRequests.slice(before), calls);
      assert.equal(existsSync(join(home, identity)), false);
      // A partly extracted unsafe archive is set aside with the rest: nothing stays staged.
      assert.equal(existsSync(join(home, '.cma/staging', rejectedRequest.rt_op_id, 'checkout', identity)), false);
      // The discard is final: the same request gets the same refusal without another source read.
      assert.deepEqual(await initialize(rejectedRequest, 2, 422), refusal);
      assert.deepEqual(sourceRequests.slice(before), calls);
      assert.equal(readFileSync(join(home, 'existing.txt'), 'utf8'), 'PRESERVE_EXISTING_04');
      assert.equal(readFileSync(join(cwd, 'proof.txt'), 'utf8'), 'FIXED_SOURCE_04\n');
      assert.equal((await initialize(request, 1)).receipt.workspace.resolved_commit, checkoutCommit);
    }
    sourceBehavior = 'partial';
    const partial = prepareRequest('wks_partial', 'partial');
    const interrupted = initialize(partial, 2).catch(() => undefined);
    for (let attempt = 0; !partialArchiveRequested; attempt++) {
      assert(attempt < 100, 'runtime did not request the pinned archive');
      await delay(20);
    }
    const resolutionsBeforeRestart = resolutions;
    const readsBeforeRestart = sourceRequests.length;
    await stop(runtime);
    await interrupted;
    await start();
    // Nothing was recorded before the interruption, so the same request is
    // prepared again from the source instead of adopting the unrecorded checkout.
    const { receipt: redone } = await initialize(partial, 2);
    assert.equal(redone.rt_op_id, partial.rt_op_id);
    assert.equal(redone.workspace.source_commit, sourceCommit);
    assert.equal(resolutions, resolutionsBeforeRestart + 1);
    assert.deepEqual(sourceRequests.slice(readsBeforeRestart), ['', '/commits', '/zipball/' + sourceCommit]);
    assert.equal(readFileSync(join(home, 'partial/proof.txt'), 'utf8'), 'FIXED_SOURCE_04\n');
    assert.deepEqual((await initialize(partial, 2)).receipt, redone);
    assert.equal(sourceRequests.length, readsBeforeRestart + 3);
    assert.deepEqual((await initialize(request, 1)).receipt, prepared);
    assert.equal(readFileSync(join(home, 'existing.txt'), 'utf8'), 'PRESERVE_EXISTING_04');
    console.log(JSON.stringify({ interruptedPreparation: 'prepared_again', sourceCommit: redone.workspace.source_commit }));
  } finally {
    await bridge?.close();
    await stop(runtime);
    server.closeAllConnections();
    await new Promise((resolve) => server.close(resolve));
    rmSync(directory, { recursive: true, force: true });
  }
});
