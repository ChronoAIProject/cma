import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { setTimeout as sleep } from 'node:timers/promises';
import { probe } from './runtime-image-probe.mjs';

const done = Symbol('workspace observations collected');
const urlPath = '/runtime/workspaces/initialize';
const send = globalThis.fetch;
let workspaceCalls = 0;
let original;
let stage = 'runtime-ready';

globalThis.fetch = async (url, options) => {
  if (new URL(url).pathname !== urlPath) return send(url, options);
  const response = await send(url, options);
  workspaceCalls++;
  const label = workspaceCalls === 1 ? 'first' : 'same-key';
  console.log(label, 'HTTP', response.status);
  assert.equal(response.status, 200);
  const reply = await response.clone().json();
  if (workspaceCalls === 1) {
    original = reply;
    return response;
  }
  assert.equal(workspaceCalls, 2);
  assert.deepEqual(reply, original);
  assert.equal(readFileSync('/home/cma/ci-batch/setup-count', 'utf8'), 'setup');
  assert.equal(readFileSync('/home/cma/ci-batch/owner-work.txt', 'utf8'), 'retained work');

  const envelope = JSON.parse(options.body);
  envelope.authority_fence++;
  envelope.provenance.originating_fence = envelope.authority_fence;
  envelope.request.rt_op_id = createHash('sha256').update('second workspace').digest('hex');
  envelope.request.workspace.workspace_id += '-second';
  envelope.request.workspace.name += '-second';
  const fresh = await send(url, { ...options, body: JSON.stringify(envelope) });
  console.log('fresh-workspace HTTP', fresh.status);
  assert.equal(fresh.status, 200);
  const { receipt } = await fresh.json();
  assert.equal(receipt.rt_op_id, envelope.request.rt_op_id);
  assert.equal(receipt.workspace.workspace_id, envelope.request.workspace.workspace_id);
  assert.equal(readFileSync('/home/cma/ci-batch-second/setup-count', 'utf8'), 'setup');

  const counter = () => Number(readFileSync('/home/cma/ci-writer', 'utf8'));
  const initial = counter();
  for (let i = 0; i < 100 && counter() <= initial; ++i) await sleep(20);
  assert.ok(initial > 0 && counter() > initial);
  console.log('install daemon counter advanced after fresh Workspace');
  throw done;
};

try {
  await probe(value => { stage = value; });
  process.exitCode = 1;
} catch (error) {
  if (error !== done) {
    console.error('Workspace control failed at', stage);
    process.exitCode = 1;
  }
}
