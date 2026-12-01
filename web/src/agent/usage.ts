import type { ConversationState } from './model';
import { number, object } from './conversationValues';
import { visibleTurnText } from './tokenEstimate';

export function durableUsage(state: ConversationState, kind: Readonly<Record<string, unknown>>) {
  const inputTokens = number(kind.input_tokens);
  const outputTokens = number(kind.output_tokens);
  const contextUsed = number(kind.context_used);
  if (inputTokens === undefined || outputTokens === undefined || contextUsed === undefined) {
    return state;
  }
  const turnSequence = number(kind.turn_sequence);
  const currentTurn =
    turnSequence === undefined
      ? state.usage?.currentTurn
      : {
          turnSequence,
          inputTokens: number(kind.turn_input_tokens) ?? 0,
          cachedInputTokens: number(kind.turn_cached_input_tokens),
          outputTokens: number(kind.turn_output_tokens) ?? 0,
        };
  return {
    ...state,
    visibleUsageAnchor:
      currentTurn !== undefined &&
      String(currentTurn.turnSequence) === state.activeRunId &&
      (state.usage?.currentTurn?.turnSequence !== currentTurn.turnSequence ||
        state.usage.currentTurn.inputTokens !== currentTurn.inputTokens ||
        state.usage.currentTurn.outputTokens !== currentTurn.outputTokens)
        ? { ...currentTurn, parts: visibleTurnText(state) }
        : state.visibleUsageAnchor,
    turnUsage:
      currentTurn === undefined
        ? state.turnUsage
        : { ...state.turnUsage, [currentTurn.turnSequence]: currentTurn },
    usage: {
      agentId: state.usage?.agentId ?? '',
      throughSeq: state.cursor,
      inputTokens,
      cachedInputTokens: number(kind.cached_input_tokens),
      outputTokens,
      contextUsed,
      contextWindow: number(kind.context_window),
      currentTurn,
    },
  };
}

export function liveUsage(state: ConversationState, value: unknown): ConversationState {
  const usage = object(value);
  if (usage === undefined) return state;
  const turn = object(usage.currentTurn);
  return durableUsage(state, {
    input_tokens: usage.inputTokens,
    cached_input_tokens: usage.cachedInputTokens,
    output_tokens: usage.outputTokens,
    context_used: usage.contextUsed,
    context_window: usage.contextWindow,
    turn_sequence: turn?.turnSequence,
    turn_input_tokens: turn?.inputTokens,
    turn_cached_input_tokens: turn?.cachedInputTokens,
    turn_output_tokens: turn?.outputTokens,
  });
}
