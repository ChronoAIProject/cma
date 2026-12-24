import { act, renderHook, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { ApiError } from '@cma/client';
import type { AgentLiveEvent, SandboxDetail } from '../api/types';
import { deferred } from '../data/testing/deferred.test-support';
import { AGENT_DETAIL, AGENT_TRANSCRIPT, agentClient } from '../test/agent';
import { sandboxFixture } from '../test/hierarchy';
import { useAgentController } from './controller';
import { olderProtocol } from './olderProtocol.fixture';

beforeEach(() => sessionStorage.clear());
afterEach(() => vi.useRealTimers());

const saving: SandboxDetail = {
  ...sandboxFixture(),
  lifecycle: {
    pause: { allowed: false, reason: 'checkpoint_in_progress' },
    revive: { allowed: false, reason: 'not_paused' },
  },
};

const pausing: SandboxDetail = {
  ...sandboxFixture('pausing'),
  lifecycle: {
    ...sandboxFixture('pausing').lifecycle!,
    operation: {
      opId: 'pause-operation',
      opKind: 'pause_sandbox',
      phase: 'executing',
    },
  },
};

it('guards direct sends and approvals during an operator Pause without affecting retained history', async () => {
  const runAgent = vi.fn();
  const client = agentClient({
    ...olderProtocol(),
    readSandbox: async () => pausing,
    runAgent,
  });
  const { result } = renderHook(() => useAgentController(client, 'agt_1', { viewerId: 'alice' }));
  await waitFor(() => expect(result.current.inputAvailability.notice).toContain('Pausing'));
  act(() => {
    expect(result.current.messages.send('Do not queue during Pause')).toBe(false);
  });
  await act(() => result.current.approve('approval-local', 'allow'));
  expect(runAgent).not.toHaveBeenCalled();
  expect(result.current.state).toMatchObject({
    status: 'ready',
    conversation: {
      messages: expect.arrayContaining([
        expect.objectContaining({ content: 'The repository is ready.' }),
      ]),
    },
  });
});

it('guards sends and approvals during capture, missing metadata and stale reads without dropping history', async () => {
  vi.useFakeTimers();
  const readSandbox = vi
    .fn()
    .mockResolvedValueOnce(saving)
    .mockRejectedValueOnce(new Error('offline'))
    .mockResolvedValueOnce({ ...sandboxFixture(), lifecycle: undefined })
    .mockResolvedValue(sandboxFixture());
  const runAgent = vi.fn().mockResolvedValue(undefined);
  const client = agentClient({ ...olderProtocol(), readSandbox, runAgent });
  const { result } = renderHook(() => useAgentController(client, 'agt_1', { viewerId: 'alice' }));
  await act(() => vi.advanceTimersByTimeAsync(0));
  for (const delay of [0, 1500, 1500]) {
    await act(() => vi.advanceTimersByTimeAsync(delay));
    act(() => {
      expect(result.current.messages.send('Keep this input')).toBe(false);
    });
    await act(() => result.current.approve('approval-local', 'allow'));
    expect(runAgent).not.toHaveBeenCalled();
    expect(result.current.state).toMatchObject({
      status: 'ready',
      conversation: {
        messages: expect.arrayContaining([
          expect.objectContaining({ content: 'The repository is ready.' }),
        ]),
      },
    });
  }
  await act(() => vi.advanceTimersByTimeAsync(6000));
  await act(async () => {
    expect(result.current.messages.send('Explicit retry')).toBe(true);
    await vi.advanceTimersByTimeAsync(0);
  });
  await act(() => result.current.approve('approval-local', 'allow'));
  expect(runAgent).toHaveBeenCalledTimes(2);
});

it('permits a normal paused message and never consults Pause eligibility for it', async () => {
  const runAgent = vi.fn().mockResolvedValue(undefined);
  const client = agentClient({
    ...olderProtocol(),
    readAgent: async () => ({ ...AGENT_DETAIL, status: 'paused' }),
    readSandbox: async () => sandboxFixture('paused'),
    runAgent,
  });
  const { result } = renderHook(() => useAgentController(client, 'agt_1', { viewerId: 'alice' }));
  await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
  act(() => {
    result.current.messages.send('Continue from pause');
  });
  await waitFor(() => expect(runAgent).toHaveBeenCalledOnce());
});

it.each(['paused', 'retired', 'replaced', 'revoked', 'active'] as const)(
  'checks %s after Send instead of admitting from a retry already in flight',
  async (status) => {
    vi.useFakeTimers();
    const active: SandboxDetail = { ...sandboxFixture(), owner: 'alice' };
    const beforeSend = deferred<SandboxDetail>();
    const afterSend = deferred<SandboxDetail>();
    const readSandbox = vi
      .fn(async () => active)
      .mockResolvedValueOnce(active)
      .mockRejectedValueOnce(new ApiError(503, 'Unavailable'))
      .mockReturnValueOnce(beforeSend.promise)
      .mockReturnValueOnce(afterSend.promise);
    const runAgent = vi.fn().mockResolvedValue(undefined);
    const client = agentClient({ ...olderProtocol(), readSandbox, runAgent });
    const { result } = renderHook(() => useAgentController(client, 'agt_1', { viewerId: 'alice' }));
    const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
    await advance(0);
    await advance(60_000);
    expect(result.current.inputAvailability.allowed).toBe(true);
    await advance(5000);
    expect(readSandbox).toHaveBeenCalledTimes(3);

    const accepted = vi.fn();
    await act(async () => {
      result.current.messages.send('Keep this text', undefined, accepted);
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(runAgent).not.toHaveBeenCalled();
    await act(async () => beforeSend.resolve(active));
    expect(runAgent).not.toHaveBeenCalled();
    expect(readSandbox).toHaveBeenCalledTimes(4);
    await act(async () => {
      if (status === 'revoked') afterSend.reject(new ApiError(403, 'Refused'));
      else if (status === 'replaced')
        afterSend.resolve({ ...active, runtimeVersion: '2.0.0', revision: active.revision + 1 });
      else
        afterSend.resolve({
          ...sandboxFixture(status),
          owner: active.owner,
          revision: active.revision + 1,
        });
      await vi.advanceTimersByTimeAsync(0);
    });

    expect(runAgent).toHaveBeenCalledTimes(status === 'active' ? 1 : 0);
    if (status !== 'active') expect(accepted).not.toHaveBeenCalled();
  },
);

it('does not interrupt or abort pending admission, then allows Stop after a real run starts', async () => {
  let onEvent: ((event: AgentLiveEvent) => void) | undefined;
  let runSignal: AbortSignal | undefined;
  const runAgent = vi.fn(
    (_request, options) =>
      new Promise<void>((_resolve, reject) => {
        onEvent = options.onEvent;
        runSignal = options.signal;
        options.signal.addEventListener('abort', () => reject(new Error('aborted')), {
          once: true,
        });
      }),
  );
  const interruptAgent = vi.fn().mockResolvedValue(undefined);
  const client = agentClient({ ...olderProtocol(), runAgent, interruptAgent });
  const onHierarchyChange = vi.fn();
  const { result, unmount } = renderHook(() =>
    useAgentController(client, 'agt_1', { viewerId: 'alice', onHierarchyChange }),
  );
  await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
  act(() => {
    result.current.messages.send('Await admission');
  });
  await waitFor(() => expect(runAgent).toHaveBeenCalledOnce());
  expect(result.current.input.messages).toMatchObject([{ delivery: { phase: 'sending' } }]);
  await act(() => result.current.interrupt());
  expect(interruptAgent).not.toHaveBeenCalled();
  expect(runSignal?.aborted).toBe(false);
  expect(onHierarchyChange).not.toHaveBeenCalled();
  act(() => onEvent?.({ type: 'RUN_STARTED', threadId: 'agt_1', runId: '5', cursor: 5 }));
  await act(() => result.current.interrupt());
  expect(interruptAgent).toHaveBeenCalledOnce();
  // The answer to the message also carries the end of this response.
  expect(runSignal?.aborted).toBe(false);
  expect(onHierarchyChange).toHaveBeenCalledOnce();
  unmount();
  expect(runSignal?.aborted).toBe(true);
});

it.each(['saving', 'pausing', 'read_failed'] as const)(
  'keeps an actual ongoing turn interruptible when Sandbox observation is %s',
  async (mode) => {
    const interruptAgent = vi.fn().mockResolvedValue(undefined);
    const client = agentClient({
      readSandbox:
        mode !== 'read_failed'
          ? async () => (mode === 'saving' ? saving : pausing)
          : async () => {
              throw new Error('offline');
            },
      readAgentTranscript: async () => ({
        ...AGENT_TRANSCRIPT,
        turns: [{ ...AGENT_TRANSCRIPT.turns[0]!, outcome: { type: 'active' } }],
      }),
      interruptAgent,
    });
    const { result } = renderHook(() => useAgentController(client, 'agt_1', { viewerId: 'alice' }));
    await waitFor(() => expect(result.current.state.status).toBe('ready'));
    expect(result.current.inputAvailability.allowed).toBe(false);
    await act(() => result.current.interrupt());
    expect(interruptAgent).toHaveBeenCalledOnce();
  },
);
