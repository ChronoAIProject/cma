import { act, renderHook, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createClient } from '@cma/client';
import type { AgentLiveEvent, AgentTranscript } from '../api/types';
import { readableClient } from '../test/agentController';
import { AGENT_DETAIL, AGENT_TRANSCRIPT, AGENT_USAGE } from '../test/agent';
import { useAgentController } from './controller';
import { loadAgent } from './loadAgent.fixture';
import { olderProtocol } from './olderProtocol.fixture';

beforeEach(() => sessionStorage.clear());
afterEach(() => vi.useRealTimers());

describe('Agent controller operations', () => {
  it('replays an accepted AG-UI run from its tool cursor without a send error on EOF', async () => {
    const frame = (type: string, cursor: number, fields = {}) =>
      `id: ${cursor}\ndata: ${JSON.stringify({ type, threadId: 'agt_1', runId: '5', ...fields })}\n\n`;
    const sse = (body: BodyInit) =>
      new Response(body, { headers: { 'content-type': 'text/event-stream' } });
    const fetch = vi.fn<typeof globalThis.fetch>(async (input, init) => {
      if (init?.method === 'POST')
        return sse(
          frame('RUN_STARTED', 5) +
            frame('TOOL_CALL_START', 6, { toolCallId: 'check', toolCallName: 'Check' }),
        );
      const resume = String(input).includes('starting_after=6');
      return sse(
        new ReadableStream({
          start(controller) {
            if (resume)
              controller.enqueue(
                new TextEncoder().encode(
                  frame('TOOL_CALL_END', 7, { toolCallId: 'check' }) +
                    frame('RUN_FINISHED', 8, { outcome: { type: 'complete' } }),
                ),
              );
          },
        }),
      );
    });
    const { agui } = createClient({ fetch });
    const client = readableClient({
      ...olderProtocol(),
      runAgent: agui.run.bind(agui),
      replayAgent: agui.replay.bind(agui),
    });
    const view = renderHook(() => useAgentController(client, 'agt_1', { viewerId: 'alice' }));
    await waitFor(() => expect(view.result.current.inputAvailability.allowed).toBe(true));
    const accepted = vi.fn();
    act(() => {
      view.result.current.messages.send('Check', undefined, accepted);
    });
    await waitFor(() =>
      expect(view.result.current.state).toMatchObject({
        conversation: { cursor: 8, activeRunId: undefined, turnOutcomes: { '5': 'completed' } },
      }),
    );
    expect(accepted).toHaveBeenCalledExactlyOnceWith('5');
    expect(fetch.mock.calls.map(([, init]) => init?.method)).toEqual(['GET', 'POST', 'GET']);
    expect(view.result.current.actionError).toBeUndefined();
    view.unmount();
  });

  it('does not call AG-UI input sent or lost on EOF before the first event', async () => {
    const fetch = vi.fn(
      async () => new Response('', { headers: { 'content-type': 'text/event-stream' } }),
    );
    const { agui } = createClient({ fetch });
    const client = readableClient({ ...olderProtocol(), runAgent: agui.run.bind(agui) });
    const view = renderHook(() => useAgentController(client, 'agt_1', { viewerId: 'alice' }));
    await waitFor(() => expect(view.result.current.inputAvailability.allowed).toBe(true));
    const accepted = vi.fn();
    act(() => {
      view.result.current.messages.send('Keep this text', undefined, accepted);
    });
    await waitFor(() =>
      expect(view.result.current.input.messages).toMatchObject([
        { text: 'Keep this text', delivery: { phase: 'unconfirmed' } },
      ]),
    );
    expect(accepted).not.toHaveBeenCalled();
    expect(fetch).toHaveBeenCalledOnce();
    view.unmount();
  });
  it.each(['live-fragment', 'committed-stream'] as const)(
    'reconciles a %s on snapshot-only progress without duplicating messages or regressing live state',
    async (messageMode) => {
      vi.useFakeTimers();
      const turn = AGENT_TRANSCRIPT.turns[0]!;
      let transcript: AgentTranscript = {
        ...AGENT_TRANSCRIPT,
        throughSeq: 2,
        turns: [{ ...turn, messages: [turn.messages[0]!], outcome: { type: 'active' } }],
      };
      let onEvent: ((event: AgentLiveEvent) => void) | undefined;
      const client = readableClient({
        readAgent: vi.fn().mockResolvedValue({
          ...AGENT_DETAIL,
          firstMessage: { state: 'execution_observed', queuedAt: AGENT_DETAIL.createdAt },
        }),
        readAgentTranscript: async () => transcript,
        readSandboxEvents: async () => [],
        replayAgent: async (_id: string, options: { onEvent: (event: AgentLiveEvent) => void }) => {
          onEvent = options.onEvent;
        },
      });
      const { result, unmount } = renderHook(() => useAgentController(client, 'agt_1'));
      await act(() => vi.advanceTimersByTimeAsync(0));
      act(() => {
        if (messageMode === 'live-fragment') {
          onEvent?.({
            type: 'TEXT_MESSAGE_CONTENT',
            threadId: 'agt_1',
            runId: '1',
            messageId: 'live-1',
            delta: 'Inspecting',
            'cma:live': true,
          });
        } else {
          onEvent?.({
            type: 'TEXT_MESSAGE_START',
            threadId: 'agt_1',
            runId: '1',
            messageId: 'msg_3',
            role: 'assistant',
          });
          onEvent?.({
            type: 'TEXT_MESSAGE_CONTENT',
            threadId: 'agt_1',
            runId: '1',
            messageId: 'msg_3',
            delta: 'The repository is ready.',
          });
          onEvent?.({
            type: 'TEXT_MESSAGE_END',
            threadId: 'agt_1',
            runId: '1',
            messageId: 'msg_3',
            cursor: 3,
          });
        }
        onEvent?.({
          type: 'REASONING_MESSAGE_CONTENT',
          threadId: 'agt_1',
          runId: '1',
          messageId: 'reason-1',
          delta: 'Checking tests.',
        });
      });
      transcript = {
        ...transcript,
        throughSeq: 4,
        turns: [
          {
            ...turn,
            messages: [
              ...turn.messages,
              {
                sequence: 4,
                role: 'user',
                content: 'Check the tests.',
                appendedAt: AGENT_DETAIL.updatedAt,
              },
            ],
            outcome: { type: 'active' },
          },
        ],
      };
      await act(() => vi.advanceTimersByTimeAsync(1500));
      if (result.current.state.status !== 'ready') throw new Error('Agent did not load');
      expect(result.current.state.conversation.messages.map((message) => message.id)).toEqual([
        'event:2',
        'event:3',
        'event:4',
      ]);
      expect(result.current.state.conversation.messages[1]?.content).toBe(
        'The repository is ready.',
      );
      expect(result.current.state.conversation.reasoning[0]?.content).toBe('Checking tests.');
      expect(result.current.state.conversation.activeRunId).toBe('1');
      act(() => onEvent?.({ type: 'RUN_STARTED', threadId: 'agt_1', runId: '6', cursor: 6 }));
      await act(() => vi.advanceTimersByTimeAsync(1500));
      if (result.current.state.status !== 'ready') throw new Error('Agent did not load');
      expect(result.current.state.conversation.activeRunId).toBe('6');
      expect(result.current.state.conversation.cursor).toBe(6);
      unmount();
    },
  );
  it('keeps an AG-UI Stop for a completed turn from interrupting its successor', async () => {
    const interruptAgent = vi.fn();
    let replay!: (event: AgentLiveEvent) => void;
    const client = readableClient({
      interruptAgent,
      replayAgent: async (_id: string, options: { onEvent: typeof replay }) => {
        replay = options.onEvent;
      },
    });
    const { result } = renderHook(() => useAgentController(client, 'agt_1'));
    await waitFor(() => expect(replay).toBeDefined());
    const threadId = 'agt_1';
    act(() => replay({ type: 'RUN_STARTED', threadId, runId: '5', cursor: 5 }));
    expect(result.current.state).toMatchObject({ conversation: { activeRunId: '5' } });
    const originalStop = result.current.interrupt;
    act(() => {
      replay({ type: 'RUN_FINISHED', threadId, runId: '5', cursor: 6 });
      replay({ type: 'RUN_STARTED', threadId, runId: '7', cursor: 7 });
    });
    expect(result.current.state).toMatchObject({ conversation: { activeRunId: '7' } });
    await act(originalStop);
    expect(interruptAgent).not.toHaveBeenCalled();
    await act(result.current.interrupt);
    expect(interruptAgent).toHaveBeenCalledOnce();
  });

  it('reports replay transport loss without inventing a failed Agent run', async () => {
    const replayAgent = vi.fn().mockRejectedValue(new Error('The stream disconnected.'));
    const client = readableClient({ replayAgent });
    const expected = await loadAgent(client, 'agt_1', new AbortController().signal);
    const { result } = renderHook(() => useAgentController(client, 'agt_1'));
    await waitFor(() =>
      expect(result.current.actionError).toBe(
        'Live Agent updates are unavailable. The stream disconnected.',
      ),
    );
    expect(result.current.state.status).toBe('ready');
    if (result.current.state.status !== 'ready') throw new Error('Agent was not loaded');
    expect(result.current.state.conversation).toEqual(expected.conversation);
    act(() => result.current.clearActionError());
    expect(result.current.actionError).toBeUndefined();
  });

  it('ignores replay failures after navigation cancels the stream', async () => {
    let rejectReplay: ((error: Error) => void) | undefined;
    const client = readableClient({
      replayAgent: vi.fn(
        () =>
          new Promise<void>((_resolve, reject) => {
            rejectReplay = reject;
          }),
      ),
    });
    const { result, rerender } = renderHook(
      ({ agentId }: { agentId: string | undefined }) => useAgentController(client, agentId),
      { initialProps: { agentId: 'agt_1' as string | undefined } },
    );
    await waitFor(() => expect(rejectReplay).toBeDefined());
    rerender({ agentId: undefined });
    await act(async () => rejectReplay?.(new Error('Cancelled connection')));
    await waitFor(() => expect(result.current.state.status).toBe('idle'));
    expect(result.current.actionError).toBeUndefined();
  });

  it('uses the Agent id as AG-UI threadId for replay and normal message runs', async () => {
    const replaySignals: AbortSignal[] = [];
    const replayAgent = vi.fn((_agentId, options) => {
      if (options.signal !== undefined) replaySignals.push(options.signal);
      return new Promise<void>(() => undefined);
    });
    const runAgent = vi.fn(async (_request, options) => {
      expect(replaySignals[0]?.aborted).toBe(true);
      options.onEvent({
        type: 'TEXT_MESSAGE_START',
        runId: '2',
        threadId: 'agt_1',
        messageId: 'msg_5',
        role: 'assistant',
      });
      options.onEvent({
        type: 'TEXT_MESSAGE_CONTENT',
        runId: '2',
        threadId: 'agt_1',
        messageId: 'msg_5',
        delta: 'Live answer',
      });
      options.onEvent({
        type: 'TEXT_MESSAGE_END',
        runId: '2',
        threadId: 'agt_1',
        messageId: 'msg_5',
      });
    });
    const client = readableClient({ ...olderProtocol(), replayAgent, runAgent });
    const { result } = renderHook(() => useAgentController(client, 'agt_1', { viewerId: 'alice' }));
    await waitFor(() => expect(result.current.state.status).toBe('ready'));
    await waitFor(() =>
      expect(replayAgent).toHaveBeenCalledWith(
        'agt_1',
        expect.objectContaining({ after: 4, onEvent: expect.any(Function) }),
      ),
    );

    await waitFor(() => expect(result.current.input.blocked).toBeUndefined());
    act(() => {
      result.current.messages.send('Continue.');
    });
    await waitFor(() => expect(replayAgent).toHaveBeenCalledTimes(2));
    expect(runAgent).toHaveBeenCalledWith(
      expect.objectContaining({
        threadId: 'agt_1',
        messages: [{ role: 'user', content: 'Continue.' }],
      }),
      expect.objectContaining({ onEvent: expect.any(Function) }),
    );
    expect(
      result.current.state.status === 'ready'
        ? result.current.state.conversation.messages.at(-1)?.content
        : undefined,
    ).toBe('Live answer');
  });

  it('submits approval resumes through the same public AG-UI run operation', async () => {
    const runAgent = vi.fn().mockResolvedValue(undefined);
    const client = readableClient({ runAgent });
    const { result } = renderHook(() => useAgentController(client, 'agt_1'));
    await waitFor(() => expect(result.current.state.status).toBe('ready'));
    await act(() => result.current.approve('approval_1', 'allow'));
    expect(runAgent).toHaveBeenCalledWith(
      expect.objectContaining({
        threadId: 'agt_1',
        resume: [
          {
            interruptId: 'approval_1',
            status: 'resolved',
            payload: { decision: 'allow' },
          },
        ],
      }),
      expect.any(Object),
    );
  });

  it('cancels an active run and resets the resource when the route changes', async () => {
    let runSignal: AbortSignal | undefined;
    const runAgent = vi.fn(
      (_request, options) =>
        new Promise<void>((_resolve, reject) => {
          runSignal = options.signal;
          options.onEvent({ type: 'RUN_STARTED', threadId: 'agt_1', runId: '5' });
          options.signal?.addEventListener('abort', () => reject(new Error('aborted')), {
            once: true,
          });
        }),
    );
    let resolveNextAgent!: (detail: typeof AGENT_DETAIL) => void;
    const nextAgent = new Promise<typeof AGENT_DETAIL>((resolve) => {
      resolveNextAgent = resolve;
    });
    const client = readableClient({
      ...olderProtocol(),
      readAgent: async (id: string) => (id === 'agt_1' ? AGENT_DETAIL : nextAgent),
      readAgentTranscript: async (id: string) => ({ ...AGENT_TRANSCRIPT, agentId: id }),
      readAgentUsage: async (id: string) => ({ ...AGENT_USAGE, agentId: id }),
      runAgent,
    });
    const { result, rerender } = renderHook(
      ({ agentId }: { agentId: string | undefined }) =>
        useAgentController(client, agentId, { viewerId: 'alice' }),
      { initialProps: { agentId: 'agt_1' } },
    );
    await waitFor(() => expect(result.current.state.status).toBe('ready'));
    await waitFor(() => expect(result.current.input.blocked).toBeUndefined());
    act(() => {
      result.current.messages.send('Keep working.');
    });
    await waitFor(() => expect(runSignal?.aborted).toBe(false));

    rerender({ agentId: 'agt_2' });
    await waitFor(() => expect(runSignal?.aborted).toBe(true));
    await waitFor(() => expect(result.current.state.status).toBe('loading'));
    expect(result.current.input.messages).toEqual([]);
    await act(async () => {
      resolveNextAgent({
        ...AGENT_DETAIL,
        id: 'agt_2',
        worktree: { ...AGENT_DETAIL.worktree, agentId: 'agt_2' },
      });
    });
    await waitFor(() =>
      expect(result.current.state).toMatchObject({ status: 'ready', detail: { id: 'agt_2' } }),
    );
  });
});

it('propagates a failed public interrupt to desktop takeover without discarding retained history', async () => {
  const interruptAgent = vi.fn().mockRejectedValue(new Error('Stop request failed'));
  const client = readableClient({
    interruptAgent,
    readAgent: async () => ({ ...AGENT_DETAIL, status: 'working' }),
    readAgentTranscript: async () => ({
      ...AGENT_TRANSCRIPT,
      turns: AGENT_TRANSCRIPT.turns.map((turn) => ({ ...turn, outcome: { type: 'active' } })),
    }),
  });
  const { result } = renderHook(() => useAgentController(client, 'agt_1'));
  await waitFor(() => expect(result.current.state.status).toBe('ready'));
  await act(async () => {
    await expect(result.current.interruptForControl!()).rejects.toThrow('Stop request failed');
  });
  expect(interruptAgent).toHaveBeenCalledWith(
    'agt_1',
    expect.objectContaining({
      idempotencyKey: expect.any(String),
      signal: expect.any(AbortSignal),
    }),
  );
  expect(result.current.state.status).toBe('ready');
  expect(result.current.actionError).toContain('Stop request failed');
});
