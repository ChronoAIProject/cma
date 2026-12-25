import { act, renderHook, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AgentEvent } from '../api/types';
import { deferred } from '../data/testing/deferred.test-support';
import { readableClient } from '../test/agentController';
import { AGENT_DETAIL, AGENT_TRANSCRIPT, AGENT_USAGE } from '../test/agent';
import { useAgentController } from './controller';
import { loadAgent } from './loadAgent.fixture';
import { olderProtocol } from './olderProtocol.fixture';
import { ApiError } from '@cma/client';
import { failureMessage } from './failureMessage';

beforeEach(() => sessionStorage.clear());
afterEach(() => vi.useRealTimers());

describe('Agent controller loading', () => {
  it('keeps the current transcript without replaying incomplete historical tools, then recovers tools on retry', async () => {
    vi.useFakeTimers();
    let failSecondPage = true;
    const events: AgentEvent[] = [
      {
        seq: 1,
        appendedAt: AGENT_DETAIL.createdAt,
        kind: { type: 'turn_started', turn_sequence: 1 },
      },
      {
        seq: 2,
        appendedAt: AGENT_DETAIL.createdAt,
        kind: { type: 'tool_call_started', call_id: 'read', title: 'Read files' },
      },
      {
        seq: 3,
        appendedAt: AGENT_DETAIL.createdAt,
        kind: { type: 'tool_call_updated', call_id: 'read', status: 'completed' },
      },
      {
        seq: 4,
        appendedAt: AGENT_DETAIL.createdAt,
        kind: { type: 'turn_completed', turn_sequence: 1 },
      },
    ];
    const readAgentEvents = vi.fn(async (_id: string, options: { cursor: number }) => {
      if (options.cursor === 0) return { items: events.slice(0, 2), next: 2 };
      if (failSecondPage)
        throw new ApiError(
          503,
          'Authority temporarily unavailable',
          'auth_temporarily_unavailable',
        );
      return { items: events.slice(2) };
    });
    const client = readableClient({ ...olderProtocol(), readAgentEvents, runAgent: vi.fn() });
    const { result, unmount } = renderHook(() =>
      useAgentController(client, 'agt_1', { viewerId: 'alice' }),
    );
    await act(() => vi.advanceTimersByTimeAsync(0));
    expect(result.current.state).toMatchObject({
      status: 'ready',
      historyUnavailable: true,
      conversation: {
        messages: expect.arrayContaining([
          expect.objectContaining({ content: 'The repository is ready.' }),
        ]),
        toolCalls: [],
        activeRunId: undefined,
      },
    });
    expect(client.replayAgent).toHaveBeenCalledWith('agt_1', expect.objectContaining({ after: 4 }));
    await act(async () => {
      expect(result.current.messages.send('Continue while activity recovers')).toBe(true);
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(client.runAgent).toHaveBeenCalledOnce();
    failSecondPage = false;
    await act(() => vi.advanceTimersByTimeAsync(5000));
    expect(readAgentEvents.mock.calls.map((call) => call[1].cursor)).toEqual([0, 2, 0, 2]);
    expect(result.current.state).toMatchObject({
      status: 'ready',
      historyUnavailable: false,
      conversation: {
        cursor: 4,
        toolCalls: [expect.objectContaining({ id: 'read', status: 'completed' })],
        activeRunId: undefined,
      },
    });
    expect(client.replayAgent).toHaveBeenCalledWith('agt_1', expect.objectContaining({ after: 4 }));
    unmount();
  });

  const readDenials = [
    [401, 'Your sign-in has expired. Reload the page to sign in again.'],
    [403, 'You do not have access to this Agent.'],
  ] as const;

  it.each(readDenials)(
    'does not mask event-history denial %s behind the transcript',
    async (status, message) => {
      const client = readableClient({
        readAgentEvents: vi.fn().mockRejectedValue(new ApiError(status, 'Denied')),
      });
      const { result } = renderHook(() => useAgentController(client, 'agt_1'));
      await waitFor(() => expect(result.current.state).toEqual({ status: 'error', message }));
    },
  );

  it.each(readDenials)(
    'fails closed when a recovery read changes to denial %s',
    async (status, message) => {
      vi.useFakeTimers();
      const client = readableClient({
        readAgentEvents: vi
          .fn()
          .mockRejectedValueOnce(new ApiError(503, 'Unavailable'))
          .mockRejectedValue(new ApiError(status, 'Denied')),
      });
      const { result } = renderHook(() => useAgentController(client, 'agt_1'));
      await act(() => vi.advanceTimersByTimeAsync(0));
      expect(result.current.state).toMatchObject({ status: 'ready', historyUnavailable: true });
      await act(() => vi.advanceTimersByTimeAsync(5000));
      expect(result.current.state).toEqual({ status: 'error', message });
      expect(client.replayAgent).toHaveBeenCalledOnce();
      expect(vi.mocked(client.replayAgent).mock.calls[0]![1].signal?.aborted).toBe(true);
    },
  );

  it('backs off repeated transient recovery failures and cancels retries on unmount', async () => {
    vi.useFakeTimers();
    const readAgentEvents = vi.fn().mockRejectedValue(new ApiError(503, 'Unavailable'));
    const client = readableClient({ readAgentEvents });
    const { result, unmount } = renderHook(() => useAgentController(client, 'agt_1'));
    await act(() => vi.advanceTimersByTimeAsync(0));
    await act(() => vi.advanceTimersByTimeAsync(5000));
    expect(readAgentEvents).toHaveBeenCalledTimes(2);
    await act(() => vi.advanceTimersByTimeAsync(9999));
    expect(readAgentEvents).toHaveBeenCalledTimes(2);
    await act(() => vi.advanceTimersByTimeAsync(1));
    expect(readAgentEvents).toHaveBeenCalledTimes(3);
    expect(result.current.state).toMatchObject({ status: 'ready', historyUnavailable: true });
    unmount();
    await act(() => vi.advanceTimersByTimeAsync(60000));
    expect(readAgentEvents).toHaveBeenCalledTimes(3);
  });

  it('ignores a late recovery result after switching Agents', async () => {
    vi.useFakeTimers();
    let resolvePage: ((page: { items: readonly AgentEvent[] }) => void) | undefined;
    const readAgentEvents = vi
      .fn()
      .mockRejectedValueOnce(new ApiError(503, 'Unavailable'))
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            resolvePage = resolve;
          }),
      )
      .mockResolvedValue({ items: [] });
    const client = readableClient({
      readAgent: async (id: string) => ({ ...AGENT_DETAIL, id }),
      readAgentTranscript: async (agentId: string) => ({ ...AGENT_TRANSCRIPT, agentId }),
      readAgentUsage: async (agentId: string) => ({ ...AGENT_USAGE, agentId }),
      readAgentEvents,
    });
    const { result, rerender } = renderHook(({ id }) => useAgentController(client, id), {
      initialProps: { id: 'agt_1' },
    });
    await act(() => vi.advanceTimersByTimeAsync(0));
    await act(() => vi.advanceTimersByTimeAsync(5000));
    rerender({ id: 'agt_2' });
    await act(() => vi.advanceTimersByTimeAsync(0));
    await act(async () => {
      resolvePage?.({ items: [] });
    });
    expect(result.current.state).toMatchObject({
      status: 'ready',
      detail: { id: 'agt_2' },
      historyUnavailable: false,
    });
    expect(readAgentEvents.mock.calls[1]?.[1].signal.aborted).toBe(true);
  });

  it.each(['idempotency_in_flight', 'idempotency_recovery_required'])(
    'retains an unsettled %s lifecycle command key',
    async (code) => {
      const restartAgent = vi
        .fn()
        .mockRejectedValueOnce(new ApiError(409, 'The command has not settled.', code))
        .mockResolvedValue(undefined);
      const client = readableClient({
        restartAgent,
        readAgent: async () => ({ ...AGENT_DETAIL, status: 'stopped', restartAvailable: true }),
      });
      const { result } = renderHook(() => useAgentController(client, 'agt_1'));
      await waitFor(() => expect(result.current.state.status).toBe('ready'));
      await act(() => result.current.restart!());
      expect(result.current.actionError).toBe('The command has not settled.');
      await act(() => result.current.restart!());
      expect(restartAgent).toHaveBeenCalledTimes(2);
      expect(restartAgent.mock.calls[1]?.[1].idempotencyKey).toBe(
        restartAgent.mock.calls[0]?.[1].idempotencyKey,
      );
    },
  );
  it.each([
    ['the conversation is read again', undefined],
    ['its history has to wait', new ApiError(429, 'Busy', 'rate_limited', undefined, 20_000)],
  ])('offers no second restart before the new details are there, while %s', async (_, busy) => {
    const restartAgent = vi.fn().mockResolvedValue(undefined);
    const details = deferred<typeof AGENT_DETAIL>();
    const client = readableClient({
      restartAgent,
      readAgent: vi
        .fn()
        .mockResolvedValueOnce({ ...AGENT_DETAIL, status: 'stopped', restartAvailable: true })
        .mockReturnValue(details.promise),
      ...(busy && { readAgentEvents: vi.fn().mockRejectedValue(busy) }),
    });
    const { result, unmount } = renderHook(() => useAgentController(client, 'agt_1'));
    await waitFor(() =>
      expect(result.current.state).toMatchObject({
        status: 'ready',
        historyLoading: false,
        historyUnavailable: busy !== undefined,
      }),
    );
    await act(() => result.current.restart!());
    expect(result.current.state).toMatchObject({ detail: { status: 'stopped' } });
    expect(result.current.pending).toBe('restart');
    await act(() => result.current.restart!());
    expect(restartAgent).toHaveBeenCalledOnce();
    await act(async () => details.resolve(AGENT_DETAIL));
    await waitFor(() =>
      expect(result.current.state).toMatchObject({ detail: { status: AGENT_DETAIL.status } }),
    );
    expect(result.current.pending).toBeUndefined();
    unmount();
  });
  it('restores historical tool calls and approvals without duplicating transcript messages', async () => {
    const events = [
      { type: 'turn_started', turn_sequence: 1 },
      { type: 'owner_message', content: 'Inspect this repository.' },
      { type: 'tool_call_started', call_id: 'tool', title: 'Read files', status: 'completed' },
      { type: 'approval_requested', approval_id: 'approval', action: 'Write files' },
      { type: 'approval_resolved', approval_id: 'approval', decision: 'allow' },
      { type: 'agent_message', content: 'The repository is ready.' },
      { type: 'turn_completed', turn_sequence: 1 },
    ].map((kind, index) => ({ seq: index + 1, appendedAt: '2026-09-06T00:00:00Z', kind }));
    const ready = await loadAgent(
      readableClient({
        readAgentEvents: vi.fn().mockResolvedValue({ items: events }),
        readAgentTranscript: vi.fn().mockResolvedValue({
          ...AGENT_TRANSCRIPT,
          throughSeq: 7,
          turns: [
            {
              ...AGENT_TRANSCRIPT.turns[0]!,
              messages: AGENT_TRANSCRIPT.turns[0]!.messages.map((message) => ({
                ...message,
                sequence: message.role === 'assistant' ? 6 : 2,
              })),
            },
          ],
        }),
      }),
      'agt_1',
      new AbortController().signal,
    );
    expect(ready.conversation.messages).toHaveLength(2);
    expect(ready.conversation.toolCalls[0]?.title).toBe('Read files');
    expect(ready.conversation.approvals[0]?.decision).toBe('allow');
    expect(ready.conversation.activeRunId).toBeUndefined();
  });

  it.each(['empty', 'partial', 'full'] as const)(
    'restores interleaved steering and active turn from %s event replay',
    async (replay) => {
      const turn = AGENT_TRANSCRIPT.turns[0]!;
      const messages = [
        { ...turn.messages[0]!, sequence: 2 },
        { ...turn.messages[1]!, sequence: 4 },
        {
          sequence: 6,
          role: 'user' as const,
          content: 'Check the tests.',
          appendedAt: '2026-09-06T00:02:00Z',
        },
      ];
      const events: AgentEvent[] = [
        { seq: 1, appendedAt: turn.startedAt, kind: { type: 'turn_started', turn_sequence: 1 } },
        ...messages.map((message) => ({
          seq: message.sequence,
          appendedAt: message.appendedAt,
          kind: {
            type: message.role === 'user' ? 'owner_message' : 'agent_message',
            content: message.content,
          },
        })),
        {
          seq: 5,
          appendedAt: turn.startedAt,
          kind: { type: 'tool_call_started', call_id: 'tool', title: 'Inspect tests' },
        },
      ].sort((left, right) => left.seq - right.seq);
      const selected =
        replay === 'empty'
          ? []
          : replay === 'partial'
            ? events.filter((event) => [1, 2, 5].includes(event.seq))
            : events;
      const ready = await loadAgent(
        readableClient({
          readAgentTranscript: vi.fn().mockResolvedValue({
            ...AGENT_TRANSCRIPT,
            throughSeq: 6,
            turns: [{ ...turn, messages, outcome: { type: 'active' } }],
          }),
          readAgentEvents: vi.fn().mockResolvedValue({ items: selected }),
        }),
        'agt_1',
        new AbortController().signal,
      );
      expect(
        ready.conversation.messages.map(({ id, runId, role, content, at, sequence }) => ({
          id,
          runId,
          role,
          content,
          at,
          sequence,
        })),
      ).toEqual(
        messages.map((message) => ({
          id: `event:${String(message.sequence)}`,
          runId: '1',
          role: message.role,
          content: message.content,
          at: message.appendedAt,
          sequence: message.sequence,
        })),
      );
      expect(ready.conversation.activeRunId).toBe('1');
      expect(ready.conversation.cursor).toBe(6);
      if (replay !== 'empty') {
        const chronology = [...ready.conversation.messages, ...ready.conversation.toolCalls]
          .sort((left, right) => left.order! - right.order!)
          .map((item) => item.id);
        expect(chronology).toEqual(['event:2', 'event:4', 'tool', 'event:6']);
      }
    },
  );

  it('keeps a newer replayed completion over an active transcript snapshot', async () => {
    const ready = await loadAgent(
      readableClient({
        readAgentTranscript: vi.fn().mockResolvedValue({
          ...AGENT_TRANSCRIPT,
          turns: [{ ...AGENT_TRANSCRIPT.turns[0]!, outcome: { type: 'active' } }],
        }),
        readAgentEvents: vi.fn().mockResolvedValue({
          items: [
            {
              seq: 5,
              appendedAt: AGENT_DETAIL.updatedAt,
              kind: { type: 'turn_completed', turn_sequence: 1 },
            },
          ],
        }),
      }),
      'agt_1',
      new AbortController().signal,
    );
    expect(ready.conversation.messages).toHaveLength(2);
    expect(ready.conversation.activeRunId).toBeUndefined();
    expect(ready.conversation.cursor).toBe(5);
  });

  it.each(['empty', 'partial', 'full'] as const)(
    'retains failed-turn recovery from %s event replay without duplicating the failure',
    async (replay) => {
      const turn = AGENT_TRANSCRIPT.turns[0]!;
      const failure = { class: 'provider_lost', detail: 'Provider disconnected.' };
      const events: AgentEvent[] = [
        { seq: 1, appendedAt: turn.startedAt, kind: { type: 'turn_started', turn_sequence: 1 } },
        ...turn.messages.map((message) => ({
          seq: message.sequence,
          appendedAt: message.appendedAt,
          kind: {
            type: message.role === 'user' ? 'owner_message' : 'agent_message',
            content: message.content,
          },
        })),
        {
          seq: 4,
          appendedAt: AGENT_DETAIL.updatedAt,
          kind: { type: 'turn_failed', turn_sequence: 1, failure },
        },
      ];
      const ready = await loadAgent(
        readableClient({
          readAgentTranscript: vi.fn().mockResolvedValue({
            ...AGENT_TRANSCRIPT,
            turns: [{ ...turn, outcome: { type: 'failed', failure } }],
          }),
          readAgentEvents: vi.fn().mockResolvedValue({
            items: replay === 'empty' ? [] : replay === 'partial' ? events.slice(0, 2) : events,
          }),
        }),
        'agt_1',
        new AbortController().signal,
      );
      expect(ready.conversation.recovery).toHaveLength(1);
      expect(ready.conversation.recovery[0]).toMatchObject({
        runId: '1',
        ...failureMessage(failure.class),
      });
      expect(ready.conversation.recovery[0]?.code).toBeUndefined();
      expect(ready.conversation.recovery[0]!.order).toBeGreaterThan(
        ready.conversation.messages.at(-1)!.order!,
      );
      expect(ready.conversation.activeRunId).toBeUndefined();
    },
  );
  it('pages durable events from the start including facts absent from the transcript', async () => {
    const readAgentEvents = vi
      .fn()
      .mockResolvedValueOnce({
        items: [
          {
            seq: 5,
            appendedAt: '2026-09-06T00:06:00Z',
            kind: { type: 'agent_message', content: 'A recovered message.' },
          },
        ],
        next: 5,
      })
      .mockResolvedValueOnce({ items: [] });
    const ready = await loadAgent(
      readableClient({ readAgentEvents }),
      'agt_1',
      new AbortController().signal,
    );
    expect(readAgentEvents).toHaveBeenNthCalledWith(
      1,
      'agt_1',
      expect.objectContaining({ cursor: 0 }),
    );
    expect(readAgentEvents).toHaveBeenNthCalledWith(
      2,
      'agt_1',
      expect.objectContaining({ cursor: 5 }),
    );
    expect(ready.conversation.messages.at(-1)?.content).toBe('A recovered message.');
  });

  it('fails closed when public projections disagree on Agent identity', async () => {
    await expect(
      loadAgent(
        readableClient({
          readAgentUsage: vi.fn().mockResolvedValue({ ...AGENT_USAGE, agentId: 'agt_2' }),
        }),
        'agt_1',
        new AbortController().signal,
      ),
    ).rejects.toThrow('Agent projections changed identity.');
  });

  it('rejects the first event page when its cursor does not advance', async () => {
    const readAgentEvents = vi.fn().mockResolvedValue({ items: [], next: 0 });
    await expect(
      loadAgent(readableClient({ readAgentEvents }), 'agt_1', new AbortController().signal),
    ).rejects.toThrow(/pagination did not advance/i);
    expect(readAgentEvents).toHaveBeenCalledOnce();
  });
});
