const assert = require('node:assert/strict');
const fs = require('node:fs');
const {randomBytes} = require('node:crypto');
const delay = ms => new Promise(resolve => setTimeout(resolve, ms));
(async () => {
  assert.equal(process.env.CMA_PROBE_POD_UID, process.argv[1]);
  let bootId;
  for (let attempt = 0; ; attempt++) {
    try {
      const response = await fetch('http://127.0.0.1:9090/readyz');
      assert.equal(response.status, 200);
      const ready = await response.json();
      assert.equal(ready.status, 'ready');
      assert.match(ready.boot_id, /^[0-9a-f]{32}$/);
      bootId = ready.boot_id;
      break;
    } catch { assert(attempt < 100); await delay(100); }
  }
  const request = JSON.parse(process.argv[2]);
  const response = await fetch('http://127.0.0.1:9090/runtime/bootstrap', {
    method: 'POST',
    headers: {'content-type': 'application/json'},
    body: JSON.stringify({
      authority_fence: 1,
      provenance: {
        originating_fence: 1,
        runtime: {
          sandbox_id: process.env.CHRONO_SANDBOX_ID,
          generation: 1,
          home_identity: process.env.CHRONO_RUNTIME_HOME_IDENTITY,
          boot_id: bootId,
        },
      },
      request,
    }),
  });
  assert.equal(response.status, 200);
  const bootstrap = await response.json();
  assert.equal(bootstrap.authority_fence, 1);
  assert.equal(bootstrap.receipt.rt_op_id, request.rt_op_id);
  assert.equal(bootstrap.receipt.default_workspace.workspace_id, request.default_workspace.workspace_id);
  const work = '/home/cma/export-probe';
  const sessions = '/home/cma/.cma/agents/agt_probe/home/sessions';
  fs.mkdirSync(work); fs.mkdirSync(sessions, {recursive: true});
  fs.writeFileSync(`${work}/changed`, 'captured content');
  fs.writeFileSync(`${work}/deleted-later`, 'captured deletion target');
  fs.writeFileSync(`${work}/payload`, randomBytes(16 * 1024 * 1024));
  fs.writeFileSync(`${sessions}/main.jsonl`, '{"payload":{"id":"probe-conversation"}}\n{"event":"captured reply"}\n');
  // This data-only campaign establishes its fixture before CSI capture.
  require('node:child_process').execFileSync('/bin/sync');
  console.log('prepared');
})().catch(() => { console.error('source preparation failed'); process.exitCode = 1; });
