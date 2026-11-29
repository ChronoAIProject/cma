import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {readFile} from 'node:fs/promises';
import {createRequire} from 'node:module';
import test from 'node:test';
import {runInNewContext} from 'node:vm';
import {createAdapter} from '../owner/adapter.mjs';

const script = await readFile(new URL('../owner/provenance_progress.js', import.meta.url), 'utf8');
const require = createRequire(import.meta.url);
const hash = value => createHash('sha256').update(value).digest('hex');
const app = 'synthetic-progress-worker', database = 'synthetic-database';
const command = (session, revision = 1) => ({findAndModify: 'agent_provenance_progress',
  $db: database, lsid: {id: session}, txnNumber: 1, autocommit: false,
  query: {_id: 'agent-provenance-v1', protocol: 1, run: 'synthetic-run', revision, fence: 1},
  new: true, update: [{$set: {owner: {$literal: 'synthetic-owner'}, revision: {$add: ['$revision', 1]}}}],
});
const candidate = (session, opid) => ({transaction_sha256: hash(session + ':1'),
  operation_sha256: hash(opid + ':' + session + ':1')});

function fixture({duplicateSuccess = false, unprovenLoser = false} = {}) {
  const winner = command('winner'), loser = command('loser', 0);
  const operations = [{opid: 10, command: winner}, {opid: 11, command: loser}];
  let released = false;
  const changes = [];
  const isWinner = filter => filter['command.lsid']?.id === 'winner';
  const profile = {find(filter) {
    let rows = [];
    if (released && filter['command.findAndModify']) {
      const success = isWinner(filter) || duplicateSuccess;
      const matched = success ? 1 : 0;
      if ((!unprovenLoser || success) && filter.nMatched === matched && filter.nModified === matched) {
        rows = [{command: isWinner(filter) ? winner : loser}];
      }
    } else if (released && filter['command.aggregate'] && isWinner(filter)) {
      rows = [{command: {...winner, aggregate: 'agents', pipeline: [{$match: {_id: 'agent'}},
        {$lookup: {from: 'agent_creation_provenance', as: 'creation', pipeline: [{$match: {_id: 'agent'}}]}}]}}];
    }
    return {limit: () => ({toArray: async () => rows})};
  }};
  const d = {getName: () => database, agent_provenance_progress: {getName: () => 'agent_provenance_progress'},
    getCollection: name => { assert.equal(name, 'system.profile'); return profile; }};
  const admin = {
    aggregate: () => ({toArray: async () => operations}),
    runCommand: async request => {
      if (request.getLog) {
        const aborted = [winner, ...(duplicateSuccess ? [loser] : [])];
        return {ok: 1, log: aborted.map(c => JSON.stringify({msg: 'Slow query', attr: {
          appName: app, errCode: 112, command: {...c, update: 'agents'},
        }}))};
      }
      changes.push(request);
      released = request.mode === 'off';
      return {ok: 1};
    },
  };
  async function run(action, claims) {
    let output;
    await runInNewContext(script, {d, admin, require, EJSON: JSON,
      scope: {action, app, agentId: 'agent', unknown: false, claims},
      print: text => { output = JSON.parse(text); }});
    return output;
  }
  return {run, operations, changes};
}

test('known abort binds both held commands until exactly one successful claim is proven', async () => {
  const f = fixture();
  const held = await f.run('sample');
  assert.deepEqual(new Set(held.claims.map(row => row.transaction_sha256)),
    new Set([candidate('winner', 10), candidate('loser', 11)].map(row => row.transaction_sha256)));
  assert.equal((await f.run('verify', held.claims)).aborted, false);
  assert.equal((await f.run('release', held.claims)).released, true);
  assert.deepEqual(await f.run('verify', held.claims), {
    aborted: true, transaction_sha256: candidate('winner', 10).transaction_sha256,
  });
});

test('claim release refuses a changed physical operation without disabling the hold', async () => {
  const f = fixture();
  const held = await f.run('sample');
  f.operations[1].opid += 1;
  await assert.rejects(f.run('release', held.claims), /provenance_progress_claim_changed/);
  assert.equal(f.changes.length, 0);
});

test('claim verification rejects two successful transactions and an unproven no-match', async () => {
  for (const options of [{duplicateSuccess: true}, {unprovenLoser: true}]) {
    const f = fixture(options);
    const held = await f.run('sample');
    await f.run('release', held.claims);
    assert.equal((await f.run('verify', held.claims)).aborted, false);
  }
});

test('known abort rejects more candidates than the two-manager boundary', async () => {
  const f = fixture();
  f.operations.push({opid: 12, command: command('third')});
  await assert.rejects(f.run('sample'), /provenance_progress_claim_candidates_unbound/);
  assert.equal(f.changes.length, 0);
});

test('claim sampling rejects an unknown command shape instead of hiding that candidate', async () => {
  const f = fixture();
  f.operations[1].command.query.protocol = 2;
  await assert.rejects(f.run('sample'), /provenance_progress_claim_candidates_unbound/);
  assert.equal(f.changes.length, 0);
});

test('provenance controls preserve fixed errors without promoting arbitrary driver output', async t => {
  let error;
  t.mock.method(globalThis, 'fetch', async () => ({ok: false, status: 500, json: async () => ({error})}));
  const adapter = createAdapter({control_origin: 'http://127.0.0.1:4321', control_token: 'synthetic-control'});
  error = 'RuntimeError:provenance_progress_control_timeout';
  await assert.rejects(adapter.provenanceBackfill({}), {message: 'provenance_progress_control_timeout'});
  error = 'RuntimeError:provenance_progress_control_timeout private_value';
  await assert.rejects(adapter.provenanceBackfill({}), failure => failure.message.startsWith('adapter provenanceBackfill:'));
  error = 'RuntimeError:provenance_progress_control_timeout';
  await assert.rejects(adapter.ownerOf({}), failure => failure.message.startsWith('adapter ownerOf:'));
});
