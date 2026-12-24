import type { V2ResponseControlRequest, V2ResponseInterruptionRequest } from '@cma/client';
import type { ControlRecord } from './controlRecord';

const at = '2026-09-16T00:00:00Z';

/** What a tab keeps about an action until the server has answered. */
export const pendingApproval = (key = 'retained', approval = 'approval'): ControlRecord => ({
  key,
  responseId: 'resp_1',
  commandId: null,
  body: {
    turn_sequence: 1,
    expected_agent_revision: 10,
    command: { type: 'resolve_approval', approval_id: approval, decision: 'allow' },
  },
});

export function commandStatus(responseId: string | null, turn = 1, completed = false) {
  return {
    object: 'cma.agent.command',
    receipt: {
      command_id: responseId === null ? 'cmd_control' : 'cmd_1',
      agent_id: 'agt_1',
      response_id: responseId,
      admitted_at: at,
      agent_order: 1,
      event_cursor: 1,
    },
    status: completed ? 'completed' : 'in_progress',
    queue_deadline: at,
    turn_sequence: turn,
    observed_cursor: 1,
    delivery: 'execution_observed',
    failure: null,
  };
}

/** A command that still waits. The client rejects a queued receipt that names a turn. */
export function queuedStatus(command = commandStatus(null)) {
  return {
    ...command,
    status: 'queued',
    turn_sequence: null,
    observed_cursor: null,
    delivery: null,
  };
}

export function observation(responseId = 'resp_1', turn = 1, revision = 10, commandId = 'cmd_1') {
  const response = commandStatus(responseId, turn);
  response.receipt.command_id = commandId;
  return {
    object: 'cma.response.controls',
    response,
    target: { response_id: responseId, turn_sequence: turn },
    agent_revision: revision,
    target_active: true,
    runtime_support: { cancel: true, steer: true, resolve_approval: true },
  };
}

export function controlReceipt(responseId: string, request: V2ResponseControlRequest) {
  return {
    object: 'cma.response.control',
    control: commandStatus(null, request.turn_sequence, true),
    target: { response_id: responseId, turn_sequence: request.turn_sequence },
    expected_agent_revision: request.expected_agent_revision,
  };
}

export function interruptionReceipt(responseId: string, request: V2ResponseInterruptionRequest) {
  const message = commandStatus('resp_interrupted_next');
  return {
    object: 'cma.response.interruption',
    control: commandStatus(null, request.turn_sequence, true),
    response: queuedStatus({
      ...message,
      receipt: { ...message.receipt, command_id: 'cmd_interrupted_next', agent_order: 2 },
    }),
    target: { response_id: responseId, turn_sequence: request.turn_sequence },
    expected_agent_revision: request.expected_agent_revision,
  };
}
