const assert = require('node:assert/strict');
const { createHash, randomBytes } = require('node:crypto');
const { setTimeout: delay } = require('node:timers/promises');

const commandPlan = { commands: [], timeout_s: 30, total_timeout_s: 60, output_limit: 4096 };
const operationId = label => createHash('sha256').update(label).digest('hex');

function supervisorFixture(origin, sandboxId, headers = {}) {
  const runtime = { sandbox_id: sandboxId, generation: 1, home_identity: randomBytes(32).toString('base64url') };
  let bootNumber = 0;
  async function ready() {
    for (let attempt = 0; ; attempt++) {
      try {
        const response = await fetch(origin + '/readyz', { signal: AbortSignal.timeout(1000) });
        assert.equal(response.status, 200);
        const { boot_id: boot } = await response.json();
        assert.equal(typeof boot, 'string');
        assert(boot.length > 0 && boot !== runtime.boot_id, 'expected a new supervisor boot');
        runtime.boot_id = boot;
        bootNumber++;
        return boot;
      } catch (error) {
        if (attempt === 60) throw error;
        await delay(100);
      }
    }
  }
  function envelope(request, { fence = bootNumber, origin = fence, workspaceId } = {}) {
    return { authority_fence: fence, provenance: { runtime, originating_fence: origin, workspace_id: workspaceId }, request };
  }
  async function post(path, body, status = 200) {
    const response = await fetch(origin + path, {
      method: 'POST', headers: { ...headers, 'content-type': 'application/json' }, body: JSON.stringify(body),
      signal: AbortSignal.timeout(30000), redirect: 'error',
    });
    const result = await response.json();
    assert.equal(response.status, status, path + ' ' + JSON.stringify(result));
    return result;
  }
  async function bootstrap(value) {
    const request = { rt_op_id: operationId('bootstrap'), credential: { value, custody_generation: 1 },
      install: commandPlan, default_workspace: { workspace_id: 'default-workspace', name: 'default-project',
        source: { type: 'init' }, clone_depth: 1 } };
    const { receipt } = await post('/runtime/bootstrap', envelope(request));
    assert.equal(receipt.rt_op_id, request.rt_op_id);
    assert.deepEqual(receipt.install_commands, []);
    assert.equal(receipt.default_workspace.workspace_id, request.default_workspace.workspace_id);
  }
  async function restore(value) {
    const request = { rt_op_id: operationId('restore-' + bootNumber), credential: { value, custody_generation: bootNumber },
      pending_dir_tombstones: [], agents: [] };
    const { receipt } = await post('/runtime/restore-reopen-batch', envelope(request));
    assert.equal(receipt.rt_op_id, request.rt_op_id);
    assert.deepEqual(receipt.agents, []);
  }
  return { ready, envelope, post, bootstrap, restore, homeIdentity: runtime.home_identity };
}

module.exports = { commandPlan, operationId, supervisorFixture };
