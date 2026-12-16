import test from 'node:test';
import assert from 'node:assert/strict';
import {API} from '../cma/core.mjs';
import {interruptAcrossOwnerLoss} from './interrupt_owner_loss.mjs';

function fixture() {
  const agentId = 'agent', record = {agentId, sandboxId: 'sandbox'};
  const calls = [];
  const before = {agent_id: agentId, am: 'a', pod_uid: 'pod-a', epoch: 7};
  const after = {agent_id: agentId, am: 'b', pod_uid: 'pod-b', epoch: 8};
  const receipt = command_id => ({command_id, agent_id: agentId, response_id: 'response-' + command_id,
    agent_order: 1, event_cursor: 2, admitted_at: '2026-01-01T00:00:00Z'});
  const cancel = receipt('cancel');
  const answer = 'WS4 complete NEXT';
  function turn(caseId, seq, interrupted) {
    const command = receipt(caseId);
    const response = {id: command.response_id, conversation: {id: agentId}, ...(interrupted
      ? {status: 'incomplete', incomplete_details: {reason: 'interrupted'}, output: []}
      : {status: 'completed', output: [{type: 'message', role: 'assistant', status: 'completed',
        content: [{type: 'output_text', text: answer}]}]})};
    const stream = {ingress_am: 'b', commandId: caseId, responseId: command.response_id,
      events: [{type: 'response.created', sequence_number: 0}, {type: 'response.' + response.status, sequence_number: 1}],
      outputText: interrupted ? undefined : answer,
      terminalResponse: structuredClone(response), done: Promise.resolve(), error: null};
    const target = {response_id: command.response_id, turn_sequence: seq};
    return {caseId, marker: caseId.toUpperCase(), input: 'send ' + caseId, path: '/controls', response, stream,
      controls: {target, runtime_support: {cancel: true}, target_active: true,
        agent_revision: 12, response: {receipt: command}}};
  }
  const old = turn('old', 10, true), next = turn('next', 15, false);
  const active = {case_id: 'old', request_count: 1, completed_effect_count: 0, active_streams: 1, released: false};
  const stopped = {...active, active_streams: 0, disconnect_count: 1};
  const finished = {...stopped, case_id: 'next', completed_effect_count: 1, disconnect_count: 0, released: true};
  const killed = {killed_am: 'a', pod_uid: 'pod-a', actual_container_exited: true};
  const admission = {status: 202, timing: {am: 'b', request_id: 'post'}, body: {target: {...old.controls.target},
    control: {receipt: cancel}, expected_agent_revision: 12}};
  const event = (seq, type, fields) => ({seq, kind: {type, ...fields}});
  const page = {items: [
    event(10, 'turn_started', {turn_sequence: 10}),
    event(11, 'owner_message', {content: old.input}),
    event(12, 'turn_interrupted', {turn_sequence: 10}),
    event(13, 'status_changed', {to: 'ready'}),
    event(14, 'available_commands_set', {}),
    event(15, 'turn_started', {turn_sequence: 15}),
    event(16, 'owner_message', {content: next.input}),
    event(17, 'agent_message', {content: answer}),
    event(18, 'turn_completed', {turn_sequence: 15}),
  ]};
  const command = (target, status) => ({receipt: target.controls.response.receipt, failure: null,
    turn_sequence: target.controls.target.turn_sequence, status});
  const reads = {
    '/api/v1/agents/agent': {id: agentId, sandbox: {id: record.sandboxId}, status: 'ready'},
    '/api/v2/commands/cancel': {receipt: structuredClone(cancel), status: 'completed'},
    '/api/v2/commands/old': command(old, 'cancelled'),
    '/api/v2/commands/next': command(next, 'completed'),
    '/api/v2/responses/response-old': old.response,
    '/api/v2/responses/response-next': next.response,
  };
  let down = false, submitted = false, restored = false;
  const api = {
    routingEnabled: true,
    async rawRequest(am, method, path) {
      assert.equal(am, 'b');
      assert.equal(method, 'GET');
      const target = down ? next : old;
      assert.equal(path, '/api/v2/commands/' + target.stream.commandId);
      return {body: command(target, 'in_progress')};
    },
    async request(am, method, path, options) {
      assert.equal(options.direct, true);
      assert.ok(down || restored);
      if (down) assert.equal(am, 'b');
      if (method === 'POST') {
        assert.equal(path, old.path);
        assert.equal(submitted, false);
        assert.deepEqual(options.body, {turn_sequence: 10, expected_agent_revision: 12, command: {type: 'cancel'}});
        submitted = true;
        calls.push('stop');
        return admission;
      }
      assert.equal(submitted, true);
      if (path.includes('/events?')) {
        assert.match(path, /after=9&/);
        calls.push('events-' + am);
        return {body: page};
      }
      assert.ok(reads[path], path);
      return {body: reads[path]};
    },
  };
  const context = {
    api, record, retainTurn: async () => {},
    adapter: {
      ownerOf: async () => down ? after : before,
      releaseTurn: async ({caseId}) => { assert.equal(caseId, 'next'); calls.push('reply'); },
      topology: async () => ({ams: {a: {ready: true, pod_uid: 'new-a'}, b: {ready: true, pod_uid: 'pod-b'}}}),
    },
    killOwner: async owner => { assert.equal(owner, before); down = true; calls.push('exit'); return killed; },
    restoreKilledAm: async () => { down = false; restored = true; calls.push('restore'); },
    sendHeld: async (subject, am, kind, reader) => {
      assert.equal(subject, record);
      if (!down) { calls.push('send'); return old; }
      assert.equal(am, 'b');
      assert.equal(reader, am);
      assert.equal(api.routingEnabled, false);
      calls.push('next');
      return next;
    },
    observeOracle: async key => key === 'next' ? finished : submitted ? stopped : active,
    waitFor: async (read, accept, {code}) => {
      const value = await read();
      if (!accept(value)) throw new Error(code);
      return value;
    },
  };
  return {context, calls, old, next, page, admission, killed, active, stopped, finished, reads, after};
}

test('the real stream reader retains split deltas and the original terminal response', async t => {
  const {next} = fixture();
  const frames = [
    {type: 'response.created', response: {id: next.response.id, conversation: next.response.conversation}},
    {type: 'response.output_text.delta', delta: 'WS4 complete '},
    {type: 'response.output_text.delta', delta: 'NEXT'},
    {type: 'response.completed', response: next.response},
  ];
  const wire = frames.map((frame, sequence_number) =>
    'data: ' + JSON.stringify({...frame, sequence_number}) + '\n\n').join('');
  const bytes = new TextEncoder().encode(wire);
  t.mock.method(globalThis, 'fetch', async () => new Response(new ReadableStream({
    start(controller) {
      for (let i = 0; i < bytes.length; i += 17) controller.enqueue(bytes.slice(i, i + 17));
      controller.close();
    },
  }), {headers: {'Content-Type': 'text/event-stream', 'X-CMA-Command-Id': 'next'}}));
  const api = new API({ams: {b: 'https://fixture.invalid'}, bearer: 'synthetic', host: 'fixture.invalid'});
  const stream = await api.rawSend('b', 'agent', next.input, next.caseId);
  await stream.done;
  assert.equal(stream.error, null);
  assert.equal(stream.outputText, 'WS4 complete NEXT');
  assert.deepEqual(stream.terminalResponse, next.response);
});

test('cancel targets the held response during actual owner loss and completes the next reply before restoration', async () => {
  const {calls, context} = fixture();
  const result = await interruptAcrossOwnerLoss(context);
  assert.deepEqual(calls, ['send', 'exit', 'stop', 'next', 'reply', 'restore', 'events-b', 'events-a']);
  assert.equal(result.cutoff, 12);
  assert.equal(context.api.routingEnabled, true);
});

for (const [name, change, expected] of [
  ['wrong owner exited', f => { f.killed.pod_uid = 'another'; }, /exit_unproven/],
  ['provider already finished', f => { f.active.completed_effect_count = 1; }, /turn_not_held/],
  ['wrong turn accepted', f => { f.admission.body.target.turn_sequence++; }, /cancel_receipt_invalid/],
  ['cancel changed agent', f => { f.admission.body.control.receipt.agent_id = 'wrong'; }, /cancel_receipt_invalid/],
  ['old epoch', f => { f.after.epoch--; }, /owner_recovery_not_proven/],
  ['cancel was only queued', f => { f.reads['/api/v2/commands/cancel'].status = 'queued'; }, /cancel_unsettled/],
  ['wrong response on stream', f => { f.old.stream.terminalResponse.id = 'other'; }, /response_identity/],
  ['stream interrupted twice', f => { f.old.stream.events.push({type: 'response.incomplete'}); }, /stream_terminal/],
  ['late terminal text', f => { f.old.response.output = [{type: 'message'}]; }, /interrupt_result/],
  ['stale stream output', f => {
    f.old.stream.events[1].sequence_number = 2;
    f.old.stream.events.splice(1, 0, {type: 'response.output_text.delta', sequence_number: 1});
  }, /produced_output/],
  ['provider not disconnected', f => { f.stopped.disconnect_count = 0; }, /interruption_unproven/],
  ['conflicting cancellation', f => { f.reads['/api/v2/commands/old'].status = 'completed'; }, /command_terminal/],
  ['truncated replay', f => { f.page.next = 18; }, /log_incomplete/],
  ['missing event', f => { f.page.items.splice(1, 1); }, /log_incomplete/],
  ['missing terminal', f => { f.page.items[2].kind = {type: 'status_changed'}; }, /turn_boundaries/],
  ['duplicate terminal', f => { f.page.items[3].kind = f.page.items[2].kind; }, /turn_boundaries/],
  ['wrong owner input', f => { f.page.items[1].kind.content = 'different'; }, /turn_input_changed/],
  ['changed streamed answer', f => { f.next.stream.outputText += 'stale'; }, /stream_answer_changed/],
  ['late old text', f => { f.page.items[3].kind = {type: 'agent_message', content: 'late'}; }, /late_or_changed/],
  ['late tool result', f => { f.page.items[3].kind = {type: 'tool_output_reported'}; }, /conversation_changed/],
  ['wrong successor conversation', f => { f.next.response.conversation.id = 'other'; }, /response_identity/],
  ['answer has stale suffix', f => { f.next.response.output[0].content[0].text += ' old'; }, /successor_output/],
  ['successor ran twice', f => { f.finished.request_count++; }, /provider_request_count/],
]) {
  test('owner loss rejects ' + name, async () => {
    const f = fixture();
    change(f);
    await assert.rejects(interruptAcrossOwnerLoss(f.context), expected);
    assert.equal(f.context.api.routingEnabled, true);
  });
}
