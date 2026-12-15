import { expect, it } from 'vitest';
import type { AgentEvent } from '../api/types';
import { agentEventKind } from '../api-client/agents/events';
import { v2AgentEventKind } from '../api-client/agent-events-v2/kinds';
import { conversationFromTranscript, foldAgentEvent, foldLiveEvent } from './conversation';
import { usageSummary } from './usageDescription';
import { composerUsage } from './usage';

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

it('keeps context and totals while the successor has not reported any usage', () => {
  const first = foldAgentEvent(initial(), event(1, { type: 'turn_started', turn_sequence: 1 }));
  const observed = foldAgentEvent(first, event(2, { ...withCache, context_window: 1_000 }));
  const stopped = foldAgentEvent(
    observed,
    event(3, { type: 'turn_interrupted', turn_sequence: 1 }),
  );
  expect(composerUsage(stopped)?.currentTurn?.inputTokens).toBe(500);
  const next = foldAgentEvent(stopped, event(4, { type: 'turn_started', turn_sequence: 4 }));
  expect(composerUsage(next)).toEqual({ ...observed.usage, currentTurn: undefined });
  expect(next.usage).toBe(observed.usage);
  const ended = foldAgentEvent(next, event(5, { type: 'turn_completed', turn_sequence: 4 }));
  expect(composerUsage(ended)?.currentTurn).toBeUndefined();
  expect(composerUsage(ended)?.contextWindow).toBe(1_000);
});

it('matches the live run to its own reported zero counts through delayed usage hydration', () => {
  const previous = foldAgentEvent(initial(), event(1, withCache));
  expect(composerUsage(previous)).toBe(previous.usage);
  const active = foldLiveEvent(
    previous,
    { type: 'RUN_STARTED', threadId: agentId, runId: '4' },
    agentId,
  );
  expect(composerUsage(active)?.currentTurn).toBeUndefined();
  const reported = foldAgentEvent(
    active,
    event(5, {
      ...snapshot,
      turn_sequence: 4,
      turn_input_tokens: 0,
      turn_output_tokens: 0,
    }),
  );
  const zero = { turnSequence: 4, inputTokens: 0, outputTokens: 0 };
  expect(composerUsage(reported)?.currentTurn).toEqual(zero);
  expect(composerUsage({ ...reported, usage: previous.usage })?.currentTurn).toEqual(zero);
});

it.each(['inputTokens', 'outputTokens'])(
  'does not substitute zero for unreported live %s',
  (missing) => {
    const observed = foldLiveEvent(
      initial(),
      {
        type: 'STATE_DELTA',
        threadId: agentId,
        runId: '1',
        delta: [
          {
            op: 'replace',
            path: '/usage',
            value: {
              inputTokens: 1_000,
              outputTokens: 20,
              contextUsed: 310,
              currentTurn: {
                turnSequence: 1,
                inputTokens: 500,
                outputTokens: 15,
                [missing]: undefined,
              },
            },
          },
        ],
      },
      agentId,
    );
    expect(composerUsage(observed)?.contextUsed).toBe(310);
    expect(composerUsage(observed)?.currentTurn).toBeUndefined();
    expect(observed.turnUsage).toBeUndefined();
  },
);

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
