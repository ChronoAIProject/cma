import { createHash, webcrypto } from 'node:crypto';
import { afterEach, expect, it, vi } from 'vitest';
import type { V2AgentStreamFrame } from '@cma/client';
import { v2AgentEvent } from '../../api-client/agent-events-v2/types';
import { conversationFromTranscript } from '../conversation';
import { cursor, item } from './controller.fixture';
import {
  noteReplayWait,
  noteTerminalProjection,
  noteTerminalUiCommit,
  retainTerminalProjections,
  terminalFrameTiming,
} from './terminalTiming';

const agent = 'agt_synthetic_terminal';
const frame: V2AgentStreamFrame = {
  type: 'cma.agent.event',
  data: v2AgentEvent({
    ...item(2, { type: 'turn_cancelled', turn_sequence: 1 }),
    agent_id: agent,
    incarnation: 'a'.repeat(64),
  }),
};

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  performance.clearMarks();
});

it('keeps browser terminal measurements off by default', () => {
  const mark = vi.spyOn(performance, 'mark');
  expect(terminalFrameTiming(frame, 1)).toBeUndefined();
  noteReplayWait(1, 'error', 3000, 2500);
  expect(mark).not.toHaveBeenCalled();
});

it('requires an explicit boolean opt-in and can stop sampling in the same document', () => {
  const mark = vi.spyOn(performance, 'mark');
  vi.stubGlobal('__CMA_TERMINAL_OBSERVATION__', 'true');
  noteReplayWait(1, 'eof', 250);
  expect(mark).not.toHaveBeenCalled();
  vi.stubGlobal('__CMA_TERMINAL_OBSERVATION__', true);
  noteReplayWait(2, 'eof', 250);
  expect(mark).toHaveBeenCalledTimes(1);
  vi.stubGlobal('__CMA_TERMINAL_OBSERVATION__', false);
  noteReplayWait(3, 'eof', 250);
  expect(mark).toHaveBeenCalledTimes(1);
});

it('drops an in-flight digest and a late cursor confirmation when sampling stops', async () => {
  let resolveDigest!: (data: ArrayBuffer) => void;
  const digest = new Promise<ArrayBuffer>((resolve) => {
    resolveDigest = resolve;
  });
  vi.stubGlobal('crypto', { subtle: { digest: vi.fn(() => digest) } });
  vi.stubGlobal('__CMA_TERMINAL_OBSERVATION__', true);
  const mark = vi.spyOn(performance, 'mark');
  const confirm = terminalFrameTiming(frame, 1);
  expect(confirm).toBeTypeOf('function');
  vi.stubGlobal('__CMA_TERMINAL_OBSERVATION__', false);
  confirm?.(cursor(2));
  resolveDigest(new ArrayBuffer(32));
  await digest;
  expect(crypto.subtle.digest).toHaveBeenCalledTimes(1);
  expect(mark).not.toHaveBeenCalled();
});

it('bounds reconnect observations and retains the selected retry deadline', () => {
  vi.stubGlobal('__CMA_TERMINAL_OBSERVATION__', true);
  for (let generation = 1; generation <= 150; generation += 1) {
    noteReplayWait(generation, 'error', 3000, 2500);
  }
  const entries = performance.getEntriesByName('cma-terminal:replay_wait');
  expect(entries).toHaveLength(128);
  expect(entries[0]).toMatchObject({
    detail: {
      generation: 1,
      reason: 'error',
      deadlineMs: entries[0]!.startTime + 3000,
      remainingMs: 3000,
      retryAfter: 2500,
    },
  });
});

it('measures the exact cursor and only a committed, current view', async () => {
  vi.stubGlobal('__CMA_TERMINAL_OBSERVATION__', true);
  vi.stubGlobal('crypto', webcrypto);
  const mark = vi.spyOn(performance, 'mark');
  const abort = new AbortController();
  const previous = conversationFromTranscript({ agentId: agent, throughSeq: 0, turns: [] });
  const next = {
    ...previous,
    cursor: 2,
    agentCursor: cursor(2),
    turnOutcomes: { 1: 'interrupted' as const },
  };
  const confirm = terminalFrameTiming(frame, 2)!;
  confirm(cursor(1));
  confirm(cursor(2));
  noteTerminalProjection(previous, next, frame, abort.signal);
  const batched = { ...next, cursor: 3, agentCursor: cursor(3) };
  retainTerminalProjections(next, batched);
  noteTerminalUiCommit(previous);
  noteTerminalUiCommit(next);
  noteTerminalUiCommit(batched);
  noteTerminalUiCommit(batched);
  const replaced = { ...next };
  noteTerminalProjection(previous, replaced, frame, abort.signal);
  const newIncarnation = { ...next, agentIncarnation: 'new' };
  retainTerminalProjections(replaced, newIncarnation);
  noteTerminalUiCommit(newIncarnation);
  const expired = { ...next };
  noteTerminalProjection(previous, expired, frame, abort.signal);
  abort.abort();
  noteTerminalUiCommit(expired);
  await vi.waitFor(() => expect(mark).toHaveBeenCalledTimes(3));
  const identity = Buffer.from(agent);
  const sequence = Buffer.alloc(8);
  const length = Buffer.alloc(8);
  sequence.writeBigUInt64BE(2n);
  length.writeBigUInt64BE(BigInt(identity.length));
  const expected = createHash('sha256')
    .update('cma-terminal-durable-v1')
    .update(length)
    .update(identity)
    .update(sequence)
    .digest('hex');
  expect(mark.mock.calls.map(([name]) => name).sort()).toEqual([
    'cma-terminal:terminal_applied',
    'cma-terminal:terminal_cursor_confirmed',
    'cma-terminal:terminal_frame_received',
  ]);
  for (const [, options] of mark.mock.calls) {
    expect(options?.detail.durableCursor).toBe(expected);
    expect(JSON.stringify(options)).not.toContain(agent);
    expect(JSON.stringify(options)).not.toContain(cursor(2));
  }
});
