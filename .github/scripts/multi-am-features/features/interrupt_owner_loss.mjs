import {isDeepStrictEqual as equal} from 'node:util';
import {assertOracle, assertOwner, assertRecovery, assertResponse, check, hash, id, other, poll, terminal} from '../cma/core.mjs';
import {observeHeldCommand} from './conversation_ingress.mjs';

function assertInterrupted(response, agentId, turn) {
  assertResponse(response, agentId, turn.stream.responseId);
  check(response.status === 'incomplete' && response.incomplete_details?.reason === 'interrupted'
    && equal(response.output, []), 'lost_owner_interrupt_result_changed');
}

function assertReply(response, agentId, next) {
  assertResponse(response, agentId, next.stream.responseId);
  const message = response.output?.[0];
  const part = message?.content?.[0];
  check(response.status === 'completed' && response.output?.length === 1
    && message?.type === 'message' && message.role === 'assistant' && message.status === 'completed'
    && message.content?.length === 1 && part?.type === 'output_text'
    && part.text === 'WS4 complete ' + next.marker, 'lost_owner_successor_output_invalid');
}

async function checkStream(turn, expected) {
  const stream = turn.stream;
  let timer;
  const timeout = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error('lost_owner_stream_timeout')), 10000);
  });
  try { await Promise.race([stream.done, timeout]); }
  finally { clearTimeout(timer); }
  const types = stream.events.map(event => event.type);
  check(stream.error === null && types[0] === 'response.created' && types.at(-1) === expected
    && stream.events.every((event, index) => event.sequence_number === index)
    && types.filter(type => ['response.completed', 'response.incomplete', 'response.failed'].includes(type)).length === 1,
  'lost_owner_stream_terminal_invalid');
  if (expected === 'response.incomplete') {
    check(!types.some(type => type.startsWith('response.output') || type.startsWith('response.mcp_call')),
      'lost_owner_cancelled_stream_produced_output');
  } else {
    check(stream.outputText === 'WS4 complete ' + turn.marker, 'lost_owner_stream_answer_changed');
  }
  return stream.terminalResponse;
}

// The held provider emits no content before release. Only the next command
// may produce text. Metadata updates need not stop with the cancelled turn.
function checkLog(page, turn, next) {
  const original = turn.controls.target.turn_sequence;
  const following = next.controls.target.turn_sequence;
  const items = page?.items;
  check(page?.next === undefined && Array.isArray(items) && items[0]?.seq === original
    && items.every((row, i) => row.seq === original + i
      && typeof row.kind?.type === 'string'), 'lost_owner_log_incomplete');
  const boundaries = items.filter(row => ['turn_started', 'turn_completed', 'turn_interrupted', 'turn_failed'].includes(row.kind.type));
  check(equal(boundaries.map(({kind}) => [kind.type, kind.turn_sequence]), [
    ['turn_started', original], ['turn_interrupted', original],
    ['turn_started', following], ['turn_completed', following],
  ]) && boundaries[2].seq === following, 'lost_owner_turn_boundaries_invalid');
  const inputs = items.filter(row => row.kind.type === 'owner_message');
  check(inputs.length === 2 && inputs[0].kind.content === turn.input && inputs[0].seq < boundaries[1].seq
    && inputs[1].kind.content === next.input && inputs[1].seq > following && inputs[1].seq < boundaries[3].seq,
  'lost_owner_turn_input_changed');
  check(items.every(({kind}) => !kind.type.startsWith('tool_') && ![
    'conversation_gap', 'runtime_generation_retired', 'conversation_opened', 'stopped',
  ].includes(kind.type)), 'lost_owner_conversation_changed');
  const output = items.filter(({kind}) => kind.type.startsWith('agent_message'));
  check(output.every(({seq}) => seq > following && seq < boundaries[3].seq)
    && output.map(row => row.kind.content).join('') === 'WS4 complete ' + next.marker,
  'lost_owner_late_or_changed_output');
  return boundaries[1].seq;
}

export async function interruptAcrossOwnerLoss({api, adapter, record, sendHeld, observeOracle, retainTurn,
  killOwner, restoreKilledAm, waitFor = poll}) {
  const {agentId, sandboxId} = record;
  const turn = await sendHeld(record, 'a', 'interrupt-owner-loss');
  const {commandId, responseId} = turn.stream;
  const before = assertOwner(await adapter.ownerOf({agentId}), agentId);
  const survivor = other(before.am);
  check(turn.stream.ingress_am === survivor && turn.controls.runtime_support?.cancel === true
    && turn.controls.target_active === true && turn.controls.target?.response_id === responseId
    && Number.isSafeInteger(turn.controls.agent_revision), 'lost_owner_active_target_missing');
  await observeHeldCommand({api, agentId, ingress: survivor, turn});
  const sequence = turn.controls.target.turn_sequence;
  const intent = {body: {turn_sequence: sequence, expected_agent_revision: turn.controls.agent_revision,
    command: {type: 'cancel'}}, key: turn.caseId + '-cancel', allowed: [202], direct: true};
  const killed = await killOwner(before);
  check(killed?.actual_container_exited === true && killed.killed_am === before.am && killed.pod_uid === before.pod_uid,
    'lost_owner_exit_unproven');
  const pending = await observeOracle(turn.caseId);
  check(pending.case_id === turn.caseId && pending.request_count === 1 && pending.active_streams === 1
    && pending.completed_effect_count === 0 && pending.released === false, 'lost_owner_turn_not_held');

  // Dispatch once, before waiting for a successor lease. The ordinary two-AM
  // router requires both replicas to be live and cannot route during this loss.
  const started = performance.now();
  const {status, body, timing} = await api.request(survivor, 'POST', turn.path, intent);
  await retainTurn('loss_cancel_receipt', {case_id: turn.caseId, am: survivor, body});
  const cancel = body?.control?.receipt;
  check(status === 202 && timing?.am === survivor && timing.request_id && body?.target?.response_id === responseId
    && body.target.turn_sequence === sequence && body.expected_agent_revision === intent.body.expected_agent_revision
    && cancel?.agent_id === agentId && id(cancel.command_id)
    && cancel.command_id !== commandId, 'lost_owner_cancel_receipt_invalid');
  const read = async (am, path) => (await api.request(am, 'GET', path, {direct: true})).body;
  const response = async (am, target) => assertResponse(
    await read(am, '/api/v2/responses/' + target), agentId, target);
  const command = async (am, receipt) => {
    const value = await read(am, '/api/v2/commands/' + receipt.command_id);
    check(equal(value?.receipt, receipt), 'lost_owner_command_receipt_changed');
    return value;
  };
  const original = await waitFor(() => response(survivor, responseId), terminal,
    {timeout: 60000, interval: 200, code: 'lost_owner_interrupt_timeout'});
  assertInterrupted(original, agentId, turn);
  const agentPath = '/api/v1/agents/' + agentId;
  const ready = await waitFor(() => read(survivor, agentPath), value => value.status === 'ready',
    {timeout: 10000, interval: 200, code: 'lost_owner_ready_timeout'});
  const terminalMs = performance.now() - started;
  check(ready.id === agentId && ready.sandbox?.id === sandboxId, 'lost_owner_agent_changed');
  const after = assertOwner(await adapter.ownerOf({agentId}), agentId);
  assertRecovery(before, after, agentId);
  const delivered = await waitFor(() => command(survivor, cancel), value => {
    check(!['cancelled', 'failed'].includes(value.status), 'lost_owner_cancel_failed');
    return value.status === 'completed';
  }, {timeout: 10000, code: 'lost_owner_cancel_unsettled'});
  assertInterrupted(await checkStream(turn, 'response.incomplete'), agentId, turn);
  const closed = await waitFor(() => observeOracle(turn.caseId), value => value.active_streams === 0,
    {timeout: 20000, code: 'lost_owner_provider_still_active'});
  assertOracle(closed, turn.caseId, 0);
  check(closed.disconnect_count === 1 && !closed.released, 'lost_owner_interruption_unproven');

  const routed = api.routingEnabled;
  let next;
  try {
    api.routingEnabled = false;
    next = await sendHeld(record, survivor, 'after-owner-loss', survivor);
  } finally {
    api.routingEnabled = routed;
  }
  await observeHeldCommand({api, agentId, ingress: survivor, turn: next});
  check(next.stream.ingress_am === survivor && next.stream.responseId !== responseId
    && next.controls.target.response_id === next.stream.responseId
    && ![commandId, cancel.command_id].includes(next.stream.commandId)
    && next.controls.target.turn_sequence > sequence, 'lost_owner_successor_reused_identity');
  await adapter.releaseTurn({caseId: next.caseId});
  const completed = await waitFor(() => response(survivor, next.stream.responseId), terminal,
    {timeout: 90000, code: 'lost_owner_successor_timeout'});
  assertReply(completed, agentId, next);
  assertReply(await checkStream(next, 'response.completed'), agentId, next);
  await restoreKilledAm();
  const topology = await adapter.topology();
  check(topology.ams[before.am]?.ready === true && topology.ams[before.am].pod_uid !== before.pod_uid
    && topology.ams[survivor]?.ready === true && topology.ams[survivor].pod_uid === after.pod_uid,
  'lost_owner_restoration_invalid');
  let cutoff;
  for (const am of [survivor, before.am]) {
    const cancelled = await command(am, turn.controls.response.receipt);
    const finished = await command(am, next.controls.response.receipt);
    check(cancelled.status === 'cancelled' && cancelled.turn_sequence === sequence
      && finished.status === 'completed' && finished.turn_sequence === next.controls.target.turn_sequence
      && equal(await command(am, cancel), delivered), 'lost_owner_command_terminal_changed');
    assertInterrupted(await response(am, responseId), agentId, turn);
    assertReply(await response(am, next.stream.responseId), agentId, next);
    const page = await read(am, agentPath + '/events?after=' + (sequence - 1) + '&limit=100&tool_output=true');
    await retainTurn('loss_terminal_events', {case_id: turn.caseId, am, page});
    const seq = checkLog(page, turn, next);
    check(cutoff === undefined || cutoff === seq, 'lost_owner_cutoff_changed');
    cutoff = seq;
  }
  assertOracle(await observeOracle(turn.caseId), turn.caseId, 0);
  assertOracle(await observeOracle(next.caseId), next.caseId, 1);
  return {killed_am: before.am, recovered_am: survivor, owner_epoch_before: before.epoch,
    owner_epoch_after: after.epoch, terminal_ms: terminalMs, cutoff, response_sha256: hash(responseId),
    cancel_sha256: hash(cancel.command_id), successor_sha256: hash(next.stream.responseId)};
}
