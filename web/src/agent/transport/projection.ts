import type { V2AgentEventItem, V2AgentEventKind, V2AgentStreamFrame } from '@cma/client';
import { orderEntries } from '../chronology';
import { foldAgentEvent, foldLiveEvent } from '../conversation';
import type { ConversationState } from '../model';
import { foldExternalApproval } from './externalApprovalProjection';
import { settleLiveRecovery, waitingForRecordedOutput } from '../liveRecovery';

/** Adapt the safe common vocabulary to the existing durable conversation reducer. */
function normalized(kind: V2AgentEventKind) {
  switch (kind.type) {
    case 'message':
      return {
        type: kind.role === 'user' ? 'owner_message' : 'agent_message',
        content: kind.content,
      };
    case 'conversation_available':
      return { type: 'conversation_opened' };
    case 'tool_started':
      return { ...kind, type: 'tool_call_started' };
    case 'tool_updated':
      return { ...kind, type: 'tool_call_updated' };
    case 'turn_cancelled':
      return { ...kind, type: 'turn_interrupted' };
    case 'authentication_required':
      return { type: 'sign_in_required' };
    default:
      return kind;
  }
}

export function foldV2Item(state: ConversationState, item: V2AgentEventItem): ConversationState {
  if (item.sequence <= state.cursor) return state;
  if (
    item.kind?.type === 'external_approval_requested' ||
    item.kind?.type === 'external_approval_resolved'
  ) {
    const next = foldExternalApproval(state, item.kind, item.sequence);
    return { ...next, cursor: item.sequence, agentCursor: item.cursor };
  }
  let next =
    item.kind === null
      ? { ...state, cursor: item.sequence }
      : foldAgentEvent(state, {
          seq: item.sequence,
          appendedAt: item.appended_at,
          retainedOutput: item.retained_output,
          kind: normalized(item.kind),
        });
  if (item.kind?.type === 'turn_started') {
    const wire = item.response_binding;
    const responseBinding =
      wire === null
        ? undefined
        : {
            responseId: wire.response_id,
            commandId: wire.command_id,
            turnSequence: wire.turn_sequence,
          };
    next = {
      ...next,
      responseBinding,
      pendingResponseBindings: responseBinding
        ? new Map(state.pendingResponseBindings).set(responseBinding.commandId, responseBinding)
        : state.pendingResponseBindings,
    };
  }
  if (item.kind?.type === 'message' && item.kind.role === 'user') {
    // The original response owns only its first input. Steering within that same
    // turn requires its own server-proven command identity, never a text match.
    const messageId = `event:${item.sequence}`;
    const recorded = state.messages.find(
      (message) => message.id === messageId && message.role === 'user',
    );
    const firstInput = !state.messages.some(
      (message) =>
        message.role === 'user' &&
        message.runId === state.activeRunId &&
        message.id !== messageId &&
        (message.sequence === undefined || message.sequence < item.sequence),
    );
    const commandId =
      item.message_command_id ??
      recorded?.commandId ??
      (firstInput ? state.responseBinding?.commandId : undefined);
    const binding =
      commandId === undefined ? undefined : state.pendingResponseBindings?.get(commandId);
    const pendingResponseBindings = binding ? new Map(state.pendingResponseBindings) : undefined;
    if (binding) pendingResponseBindings?.delete(binding.commandId);
    next = {
      ...next,
      pendingResponseBindings: pendingResponseBindings ?? state.pendingResponseBindings,
      messages: next.messages.map((message) =>
        message.id !== messageId
          ? message
          : {
              ...message,
              commandId,
              responseId:
                binding?.responseId ??
                (recorded?.commandId === commandId ? recorded?.responseId : undefined),
              runId: binding ? String(binding.turnSequence) : message.runId,
            },
      ),
    };
  }
  if (
    (item.kind?.type === 'turn_cancelled' || item.kind?.type === 'turn_completed') &&
    state.responseBinding?.turnSequence === item.kind.turn_sequence &&
    state.activeRunId === String(item.kind.turn_sequence)
  )
    next = { ...next, lastClosedResponse: state.responseBinding };
  if (next.activeRunId === undefined) next = { ...next, responseBinding: undefined };
  if (
    next.livePrefixUnverifiedRun !== undefined &&
    (next.activeRunId !== next.livePrefixUnverifiedRun ||
      (item.kind?.type === 'message' && item.kind.role === 'assistant'))
  )
    next = { ...next, livePrefixUnverifiedRun: undefined };
  if (item.kind?.type === 'stopped' || item.kind?.type === 'deleted')
    next = settleLiveRecovery({
      ...next,
      agentStatus: item.kind.type,
      agentStatusAt: item.appended_at,
      liveGapRuns: undefined,
      livePrefixUnverifiedRun: undefined,
      activeRunId: undefined,
      activeRunStartedAt: undefined,
      responseBinding: undefined,
      reasoning: [],
    });
  if (item.kind?.type === 'history_gap')
    next = gap(
      next,
      `history-gap:${item.sequence}`,
      'Some conversation updates were lost before they could be recorded.',
    );
  else if (item.kind?.type === 'turn_started')
    next = {
      ...next,
      recovery: next.recovery.filter(
        (notice) => notice.clearsOn === undefined || notice.discardedReply,
      ),
    };
  else if (
    item.kind?.type === 'turn_failed' ||
    item.kind?.type === 'turn_completed' ||
    item.kind?.type === 'turn_cancelled'
  )
    next = settleLiveRecovery(next);
  else if (item.kind?.type === 'message' && item.kind.role === 'assistant')
    next = clearLiveRecovery(next, state.activeRunId, true);
  return { ...next, agentCursor: item.cursor };
}

function clearLiveRecovery(
  state: ConversationState,
  runId: string | undefined,
  recorded: boolean,
): ConversationState {
  return {
    ...state,
    recovery: state.recovery.filter(
      (notice) =>
        notice.clearsOn === undefined ||
        (notice.runId !== undefined && notice.runId !== runId) ||
        (!recorded && notice.clearsOn === 'recorded-turn'),
    ),
  };
}

function gap(
  state: ConversationState,
  id: string,
  detail: string,
  live = false,
): ConversationState {
  if (
    live &&
    state.recovery.some((notice) => notice.discardedReply && notice.runId === state.activeRunId)
  )
    return state;
  const liveGapRuns =
    live && state.activeRunId !== undefined
      ? new Set([...(state.liveGapRuns ?? []), state.activeRunId])
      : state.liveGapRuns;
  return {
    ...state,
    liveGapRuns,
    recovery: [
      ...state.recovery.filter(
        (notice) =>
          notice.id !== id &&
          (!live || notice.clearsOn === undefined || notice.runId !== state.activeRunId),
      ),
      {
        id,
        runId: state.activeRunId,
        afterSequence: state.cursor,
        title: live
          ? state.activeRunId === undefined
            ? 'Live updates interrupted'
            : waitingForRecordedOutput
          : 'Incomplete conversation history',
        detail,
        clearsOn: live
          ? state.messages.some(
              (message) => message.liveOnly && message.runId === state.activeRunId,
            ) ||
            state.recovery.some(
              (notice) => notice.clearsOn === 'recorded-turn' && notice.runId === state.activeRunId,
            )
            ? 'recorded-turn'
            : 'live-update'
          : undefined,
      },
    ],
  };
}

export function foldV2Frame(
  state: ConversationState,
  frame: V2AgentStreamFrame,
  agent: string,
): ConversationState {
  // The SDK raises a typed read failure after this callback, enabling safe
  // reconnection without acknowledging a cursor or discarding applied history.
  if (frame.type === 'cma.agent.error') return state;
  if (frame.data.agent_id !== agent || frame.data.incarnation !== state.agentIncarnation)
    throw new Error('Agent replay changed conversation identity.');
  if (frame.type === 'cma.agent.event') return foldV2Item(state, frame.data);
  if (frame.type === 'cma.agent.live_gap') {
    if (state.agentStatus === 'stopped' || state.agentStatus === 'deleted') return state;
    const runId =
      frame.data.turn_sequence === null ? state.latestTurnId : String(frame.data.turn_sequence);
    if (runId !== undefined && state.turnOutcomes?.[runId] !== undefined) return state;
    if (frame.data.reason === 'reconnected') {
      if (runId === undefined || runId !== state.activeRunId || state.liveGapRuns?.has(runId))
        return state;
      if (
        state.messages.some((message) => message.liveOnly && message.runId === runId) ||
        state.reasoning.some((block) => block.runId === runId)
      )
        return { ...state, liveGapRuns: new Set([...(state.liveGapRuns ?? []), runId]) };
      return { ...state, livePrefixUnverifiedRun: runId };
    }
    return gap(
      state,
      `live-gap:${state.cursor}`,
      state.activeRunId === undefined
        ? 'The live connection was interrupted. Recorded messages and tool activity are retained.'
        : 'Recorded messages and tool activity are retained. Some live reply text may be missing. The visible text will be reconciled when recorded output or a turn outcome becomes available.',
      true,
    );
  }
  const event = frame.data;
  const runId = String(event.turn_sequence);
  if (state.turnOutcomes?.[runId] === 'interrupted' && event.after_sequence <= state.cursor)
    return state;
  if (runId !== state.activeRunId || event.after_sequence > state.cursor)
    throw new Error('A live update did not match the observed Agent turn.');
  if (
    event.kind === 'text_delta' &&
    state.messages.some(
      (message) =>
        message.role === 'assistant' &&
        !message.liveOnly &&
        (message.sequence ?? 0) > event.after_sequence,
    )
  )
    return state;
  if (state.liveGapRuns?.has(runId)) {
    if (
      event.kind !== 'text_delta' ||
      event.delta === '' ||
      state.recovery.some((notice) => notice.discardedReply && notice.runId === runId)
    )
      return state;
    return orderEntries(state, {
      ...state,
      recovery: [
        ...state.recovery.filter(
          (notice) => notice.clearsOn === undefined || notice.runId !== runId,
        ),
        {
          id: `partial-output:${runId}`,
          runId,
          afterSequence: event.after_sequence,
          title: waitingForRecordedOutput,
          detail: '',
          clearsOn: 'recorded-turn',
          discardedReply: true,
        },
      ],
    });
  }
  return foldLiveEvent(
    clearLiveRecovery(state, state.activeRunId, false),
    {
      type: event.kind === 'text_delta' ? 'TEXT_MESSAGE_CONTENT' : 'REASONING_MESSAGE_CONTENT',
      threadId: agent,
      runId,
      messageId: `live:${runId}:${event.message_id}`,
      delta: event.delta,
      timestamp: event.observed_at,
      'cma:live': true,
      'cma:after': event.after_sequence,
    },
    agent,
  );
}
