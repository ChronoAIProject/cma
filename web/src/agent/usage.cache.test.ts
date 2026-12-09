import { expect, it } from 'vitest';
import type { AgentEvent } from '../api/types';
import { agentEventKind } from '../api-client/agents/events';
import { v2AgentEventKind } from '../api-client/agent-events-v2/kinds';
import { conversationFromTranscript, foldAgentEvent, foldLiveEvent } from './conversation';
import { usageSummary } from './usageDescription';

const agentId = 'agent';
const snapshot = {
  type: 'usage_updated',
  input_tokens: 1_000,
  output_tokens: 20,
  context_used: 310,
  context_window: null,
  turn_sequence: 1,
  turn_input_tokens: 500,
  turn_output_tokens: 15,
} as const;
const withCache = { ...snapshot, cached_input_tokens: 800, turn_cached_input_tokens: 380 };
const event = (seq: number, kind: AgentEvent['kind']): AgentEvent => ({
  seq,
  appendedAt: '2026-01-01T00:00:00Z',
  kind,
});
const initial = () => conversationFromTranscript({ agentId, throughSeq: 0, turns: [] });

it.each([agentEventKind, v2AgentEventKind])(
  'preserves a cumulative cache subset through event decoding and replay',
  (decode) => {
    expect(decode(snapshot)).toEqual(snapshot);
    expect(decode({ ...withCache, cached_input_tokens: null })).toMatchObject({
      cached_input_tokens: null,
      turn_cached_input_tokens: 380,
    });
    const observed = foldAgentEvent(initial(), event(1, decode(withCache)));
    expect(observed.usage?.cachedInputTokens).toBe(800);
    expect(observed.usage?.currentTurn?.cachedInputTokens).toBe(380);
    expect(foldAgentEvent(observed, event(1, decode(withCache)))).toBe(observed);
    const replayed = foldAgentEvent(observed, event(2, decode(withCache)));
    expect(usageSummary(replayed.usage).total).toBe('1,020');

    const legacy = foldAgentEvent(replayed, event(3, decode(snapshot)));
    expect(usageSummary(legacy.usage).split).toBe('1,000 input · 20 output · Cache split unknown');
    expect(legacy.usage?.currentTurn?.cachedInputTokens).toBeUndefined();
    expect(foldAgentEvent(legacy, event(2, decode(withCache)))).toBe(legacy);
  },
);

it('pairs live cache evidence with its input snapshot and clears it on a partial input change', () => {
  const delta = (path: string, value: unknown) => ({
    type: 'STATE_DELTA',
    threadId: agentId,
    runId: '1',
    delta: [{ op: 'replace', path, value }],
  });
  const usage = {
    inputTokens: 1_000,
    cachedInputTokens: 800,
    outputTokens: 20,
    contextUsed: 500,
  };
  const observed = foldLiveEvent(initial(), delta('/usage', usage), agentId);
  expect(observed.usage).toMatchObject(usage);
  const contextOnly = foldLiveEvent(observed, delta('/usage/contextUsed', 400), agentId);
  expect(contextOnly.usage?.cachedInputTokens).toBe(800);
  const inputChanged = foldLiveEvent(contextOnly, delta('/usage/inputTokens', 1_100), agentId);
  expect(inputChanged.usage?.cachedInputTokens).toBeUndefined();
  expect(usageSummary(inputChanged.usage).total).toBe('1,120');
});
