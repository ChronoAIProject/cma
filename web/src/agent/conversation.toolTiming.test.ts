import { expect, it, vi } from 'vitest';
import { v2AgentEventItem } from '../api-client/agent-events-v2/types';
import type { AgentEvent, AgentLiveEvent } from '../api/types';
import { mergeTranscriptSnapshot } from './chronology';
import {
  conversationFromTranscript,
  foldAgentEvent,
  foldLiveEvent as foldLive,
} from './conversation';
import { summarizeTools } from './toolSummary';
import { toolTimingLabel } from './toolTiming';
import { foldV2Item } from './transport/projection';

const foldLiveEvent = (
  state: ReturnType<typeof conversationFromTranscript>,
  event: AgentLiveEvent,
) => foldLive(state, event, 'fixture-agent');
const empty = () =>
  conversationFromTranscript({ agentId: 'fixture-agent', throughSeq: 0, turns: [] });
const start = '2026-11-05T14:33:00.000Z';
const end = '2026-11-05T14:33:00.550Z';
const events = (finish: string): AgentEvent[] => [
  { seq: 1, appendedAt: start, kind: { type: 'turn_started', turn_sequence: 1 } },
  {
    seq: 2,
    appendedAt: start,
    kind: {
      type: 'tool_call_started',
      call_id: 'tool',
      title: 'Check fixture',
      kind: 'execute',
      status: 'running',
    },
  },
  {
    seq: 3,
    appendedAt: finish,
    kind: { type: 'tool_call_updated', call_id: 'tool', status: 'completed' },
  },
  { seq: 4, appendedAt: finish, kind: { type: 'turn_completed', turn_sequence: 1 } },
];
const live = (type: string, timestamp?: string): AgentLiveEvent => ({
  type,
  threadId: 'fixture-agent',
  runId: '1',
  toolCallId: 'tool',
  toolCallName: 'Check fixture',
  'cma:toolKind': 'execute',
  timestamp,
});

function replayTools(intervals: readonly { start: string; finish: string; title?: string }[]) {
  let state = empty();
  let sequence = 0;
  const append = (at: string, kind: unknown) => {
    sequence += 1;
    state = foldV2Item(
      state,
      v2AgentEventItem({
        sequence,
        cursor: `ag1.${'a'.repeat(64)}.${sequence}`,
        appended_at: at,
        kind,
        response_binding: null,
      }),
    );
  };
  append(start, { type: 'turn_started', turn_sequence: 1 });
  for (const [index, interval] of intervals.entries()) {
    const callId = `tool-${index}`;
    append(interval.start, {
      type: 'tool_started',
      call_id: callId,
      title: interval.title ?? 'Check fixture',
      kind: 'execute',
      status: 'running',
    });
    append(interval.finish, {
      type: 'tool_updated',
      call_id: callId,
      title: null,
      status: 'completed',
    });
  }
  append(end, { type: 'turn_completed', turn_sequence: 1 });
  return state.toolCalls;
}

it.each([
  '2026-11-05',
  '2026-02-29T14:33:00Z',
  '2026-04-31T14:33:00Z',
  '2026-11-05T14:33Z',
  '2026-11-05T14:33:00',
  '2026-11-05T24:00:00Z',
  '2026-11-05T14:33:00+01:60',
])('excludes unusable recorded timestamps from screen timing (%s)', (invalid) => {
  const title = 'xdotool click 1';
  const tools = replayTools([
    { start: invalid, finish: invalid, title },
    { start, finish: end, title },
  ]);
  expect(tools.map(toolTimingLabel)).toEqual([undefined, '0.6s']);
  expect(summarizeTools(tools).duration).toBe('0.6s');
});

it.each([
  ['2026-11-05T14:33:00.0009Z', '2026-11-05T14:33:00.0001Z', undefined],
  ['2026-11-05T14:33:00.0009Z', '2026-11-05T14:33:00.1001Z', '<0.1s'],
  ['2028-02-29T23:59:59.950+02:00', '2028-02-29T22:00:00.050Z', '0.1s'],
  ['2026-11-05T14:33:00.0000000000000000001Z', '2026-11-05T14:33:00.100Z', '<0.1s'],
])('compares the supplied fractional precision (%s to %s)', (from, to, duration) => {
  const tools = replayTools([{ start: from, finish: to }]);
  expect(tools.map(toolTimingLabel)).toEqual([duration]);
  expect(summarizeTools(tools).duration).toBe(duration);
});

it('bounds the sum of coarse command timings without claiming the group finished in one second', () => {
  const interval = { start: '2026-11-05T14:33:00Z', finish: '2026-11-05T14:33:00Z' };
  const tools = replayTools([interval, interval]);
  expect(tools.map(toolTimingLabel)).toEqual(['<1s', '<1s']);
  expect(summarizeTools(tools).duration).toBe('<2s');
});

it.each([
  [start, '<0.1s'],
  [end, '0.6s'],
])('keeps %s timing through pagination, duplicates, live takeover and reload', (finish, label) => {
  const history = events(finish);
  const firstPage = history.slice(0, 2).reduce(foldAgentEvent, empty());
  expect(summarizeTools(firstPage.toolCalls).duration).toBeUndefined();
  const restored = history.slice(2).reduce(foldAgentEvent, firstPage);
  expect(restored.toolCalls).toHaveLength(1);
  expect(summarizeTools(restored.toolCalls).duration).toBe(label);
  expect(history.reduce(foldAgentEvent, restored)).toEqual(restored);
  let streamed = foldLiveEvent(empty(), live('TOOL_CALL_START', start));
  streamed = foldLiveEvent(streamed, live('TOOL_CALL_END', finish));
  expect(streamed.toolCalls).toHaveLength(1);
  expect(summarizeTools(streamed.toolCalls).duration).toBe(label);
  const known = streamed.toolCalls[0];
  streamed = foldLiveEvent(streamed, live('TOOL_CALL_START', '2026-11-05T14:35:00Z'));
  streamed = foldLiveEvent(streamed, live('TOOL_CALL_END', '2026-11-05T14:36:00Z'));
  expect(streamed.toolCalls[0]).toEqual(known);
  const takeover = history.reduce(foldAgentEvent, streamed);
  expect(takeover.toolCalls).toHaveLength(1);
  expect(takeover.toolCalls[0]).toMatchObject({
    status: 'completed',
    startedAt: start,
    finishedAt: finish,
  });
  expect(summarizeTools(takeover.toolCalls).duration).toBe(label);
  expect(summarizeTools(mergeTranscriptSnapshot(takeover, restored).toolCalls).duration).toBe(
    label,
  );
  expect(summarizeTools(history.reduce(foldAgentEvent, empty()).toolCalls).duration).toBe(label);
});

it('does not replace absent event timestamps with browser receipt time or command text', () => {
  vi.useFakeTimers();
  try {
    vi.setSystemTime('2030-01-01T00:00:00Z');
    let state = foldLiveEvent(empty(), { ...live('TOOL_CALL_START'), toolCallName: 'sleep 1' });
    vi.advanceTimersByTime(1008);
    state = foldLiveEvent(state, live('TOOL_CALL_END'));
    expect(state.toolCalls[0]).toMatchObject({
      status: 'completed',
      startedAt: undefined,
      finishedAt: undefined,
    });
    expect(summarizeTools(state.toolCalls).duration).toBeUndefined();
  } finally {
    vi.useRealTimers();
  }
});
