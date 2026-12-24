import { deferred } from '../data/testing/deferred.test-support';
import { errorMessage, isV2InputRefusal } from './controllerError';
import { SandboxFundingContext } from '../data/sandboxStanding';
import { fundingRefusal, fundingState } from '../test/sandboxFunding';
import type { PropsWithChildren } from 'react';
import { act, renderHook } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { ApiError } from '@cma/client';
import { CommandKeys } from '../api/client';
import { AGENT_DETAIL, AGENT_TRANSCRIPT, agentClient } from '../test/agent';
import { workspaceFixture } from '../test/hierarchy';
import { useAgentActions } from './actions';
import type { AgentActionOptions } from './actionOptions';
import { conversationFromTranscript } from './conversation';
import { LiveAgents } from './live/LiveAgent';
import { harness } from './transport/controller.fixture';

function options(): AgentActionOptions {
  const client = agentClient({ runAgent: vi.fn().mockResolvedValue(undefined) });
  return {
    agentId: 'agt_1',
    client,
    live: new LiveAgents(client).find('agt_1'),
    displayed: { status: 'loading' },
    historyIncomplete: false,
    commandsBlocked: false,
    activeTurn: false,
    inputAvailability: { allowed: true },
    actionAbortRef: { current: undefined },
    actionKindRef: { current: undefined },
    replayAbortRef: { current: undefined },
    stateRef: {
      current: {
        status: 'ready',
        detail: AGENT_DETAIL,
        workspace: workspaceFixture(),
        conversation: conversationFromTranscript(AGENT_TRANSCRIPT),
      },
    },
    keys: new CommandKeys(),
    setPending: vi.fn(),
    setActionError: vi.fn(),
    setReplayRevision: vi.fn(),
    setRequestRevision: vi.fn(),
    applyLive: vi.fn(),
    reload: vi.fn(),
    errorMessage: String,
    onIdentityChange: () => false,
    options: { viewerId: 'alice' },
  };
}

it.each(['missing Agent', 'loading', 'wrong Agent', 'input held', 'busy', 'starting'] as const)(
  'reports an ordinary message not dispatched when %s prevents admission',
  async (reason) => {
    const input = options();
    const other = new AbortController();
    const value = {
      ...input,
      agentId: reason === 'missing Agent' ? undefined : input.agentId,
      inputAvailability: { allowed: reason !== 'input held' },
    };
    if (reason === 'loading') input.stateRef.current = { status: 'loading' };
    if (
      (reason === 'wrong Agent' || reason === 'starting') &&
      input.stateRef.current.status === 'ready'
    )
      input.stateRef.current = {
        ...input.stateRef.current,
        detail: {
          ...AGENT_DETAIL,
          ...(reason === 'wrong Agent' ? { id: 'agt_other' } : { status: 'starting' as const }),
        },
      };
    if (reason === 'busy') input.actionAbortRef.current = other;
    const view = renderHook(() => useAgentActions(value));
    const refused = vi.fn();
    const accepted = vi.fn();
    await act(() => view.result.current.run('Keep my draft', accepted, undefined, refused));
    expect(refused).toHaveBeenCalledExactlyOnceWith();
    expect(accepted).not.toHaveBeenCalled();
    expect(input.client.runAgent).not.toHaveBeenCalled();
    expect(input.setPending).not.toHaveBeenCalled();
    expect(input.setActionError).not.toHaveBeenCalled();
    expect(other.signal.aborted).toBe(false);
    if (reason === 'busy') expect(input.actionAbortRef.current).toBe(other);
  },
);

it.each(['send', 'steer', 'interrupt', 'approval'] as const)(
  'keeps %s callback ownership when an old action context returns',
  async (mode) => {
    const input = options();
    const view = renderHook((value) => useAgentActions(value), { initialProps: input });
    const old = view.result.current.run;
    view.rerender({ ...input, inputAvailability: { allowed: false } });
    view.rerender(input);
    const refused = vi.fn();
    await act(() =>
      old(
        mode === 'approval' ? { id: 'approval-local', decision: 'allow' } : 'Old input',
        undefined,
        undefined,
        refused,
        mode === 'approval' ? 'send' : mode,
      ),
    );
    expect(refused).toHaveBeenCalledTimes(mode === 'send' ? 1 : 0);
    expect(input.client.runAgent).not.toHaveBeenCalled();
    expect(input.setPending).not.toHaveBeenCalled();
  },
);

it.each(['same Agent', 'revoked access', 'another account', 'another Sandbox', '403'] as const)(
  'handles a Send waiting on Sandbox proof after %s',
  async (change) => {
    const input = { ...options(), errorMessage };
    const before = deferred<{ allowed: boolean }>();
    const verifyInput = vi.fn().mockReturnValue(before.promise);
    const verifyAgain = vi.fn().mockResolvedValue({ allowed: true });
    const starting = { ...input, verifyInput };
    const view = renderHook(useAgentActions, { initialProps: starting });
    const refused = vi.fn();
    let send: Promise<void> | undefined;
    act(() => {
      send = view.result.current.run('Keep my draft', undefined, undefined, refused);
    });
    expect(verifyInput).toHaveBeenCalledOnce();

    if (change === 'another account') {
      view.rerender({ ...starting, options: { viewerId: 'bob' }, verifyInput: verifyAgain });
    } else {
      view.rerender({ ...starting, inputAvailability: { allowed: false } });
      const ready = input.stateRef.current;
      if (ready.status !== 'ready') throw new Error('Expected a ready Agent');
      input.stateRef.current = {
        ...ready,
        detail: {
          ...ready.detail,
          updatedAt: '2026-09-07T00:00:00Z',
          sandbox: {
            ...ready.detail.sandbox,
            id: change === 'another Sandbox' ? 'sbx_other' : ready.detail.sandbox.id,
          },
        },
      };
      view.rerender({
        ...starting,
        verifyInput: verifyAgain,
        inputAvailability: { allowed: change !== 'revoked access' },
      });
    }

    await act(async () => {
      if (change === '403') before.reject(new ApiError(403, 'Forbidden'));
      else before.resolve({ allowed: true });
      await send;
    });
    expect(verifyAgain).toHaveBeenCalledTimes(change === 'same Agent' ? 1 : 0);
    expect(input.client.runAgent).toHaveBeenCalledTimes(change === 'same Agent' ? 1 : 0);
    expect(refused).toHaveBeenCalledTimes(change === 'same Agent' ? 0 : 1);
    if (change === 'revoked access' || change === 'another Sandbox')
      expect(input.setActionError).toHaveBeenLastCalledWith(
        'Your message wasn’t sent. Please try again.',
      );
    if (change === '403')
      expect(input.setActionError).toHaveBeenLastCalledWith(
        'You do not have access to this Agent.',
      );
  },
);

it.each(['ready', 'revoked during retry'] as const)(
  'submits one v2 input after refreshing the same Agent when access is %s',
  async (access) => {
    sessionStorage.clear();
    const transport = harness();
    const agentTransport = transport.client.agentTransport!;
    const original = await agentTransport.open('agt_1');
    const refreshed = await agentTransport.open('agt_1');
    const input = options();
    const ready = input.stateRef.current;
    if (ready.status !== 'ready' || !original || !refreshed)
      throw new Error('Expected a ready v2 Agent');
    input.stateRef.current = { ...ready, v2: original };
    const first = deferred<{ allowed: boolean }>();
    const second = deferred<{ allowed: boolean }>();
    const verifyInput = vi.fn(() => first.promise);
    const verifyAgain = vi.fn(() => second.promise);
    const starting = { ...input, client: transport.client, verifyInput };
    const view = renderHook(useAgentActions, { initialProps: starting });
    const accepted = vi.fn();
    const refused = vi.fn();
    try {
      let sending: Promise<void> | undefined;
      act(() => {
        sending = view.result.current.run('Keep my draft', accepted, undefined, refused);
      });
      const renewed = { ...starting, verifyInput: verifyAgain };
      input.stateRef.current = { ...ready, v2: refreshed };
      view.rerender(renewed);
      await act(async () => first.resolve({ allowed: true }));
      expect(verifyAgain).toHaveBeenCalledOnce();
      expect(transport.post).not.toHaveBeenCalled();

      if (access === 'revoked during retry')
        view.rerender({ ...renewed, inputAvailability: { allowed: false } });
      await act(async () => {
        second.resolve({ allowed: true });
        await sending;
      });
      const sent = access === 'ready' ? 1 : 0;
      expect(verifyAgain).toHaveBeenCalledOnce();
      expect(transport.post).toHaveBeenCalledTimes(sent);
      expect(accepted).toHaveBeenCalledTimes(sent);
      expect(refused).toHaveBeenCalledTimes(1 - sent);
      if (!sent)
        expect(input.setActionError).toHaveBeenLastCalledWith(
          'Your message wasn’t sent. Please try again.',
        );
    } finally {
      view.unmount();
      first.resolve({ allowed: false });
      second.resolve({ allowed: false });
      sessionStorage.clear();
    }
  },
);

it('retains the server guidance for a temporarily unavailable Agent', async () => {
  const input = options();
  vi.mocked(input.client.runAgent).mockRejectedValue(
    new ApiError(409, 'Wait for this Agent to become ready.', 'agent_not_ready'),
  );
  const view = renderHook(() => useAgentActions(input));
  await act(() => view.result.current.run('Keep my draft'));
  expect(input.setActionError).toHaveBeenLastCalledWith(
    'ApiError: Wait for this Agent to become ready.',
    undefined,
  );
});

it('blocks dispatch when fresh paused-Sandbox proof fails', async () => {
  const input = options();
  const dispatch = vi.fn();
  const verifyInput = vi.fn().mockResolvedValue({
    allowed: false,
    notice: 'Checking Sandbox status.',
    onPausedDispatch: dispatch,
  });
  const view = renderHook(() => useAgentActions({ ...input, verifyInput }));
  await act(() => view.result.current.run('Keep my draft'));
  expect(verifyInput).toHaveBeenCalledOnce();
  expect(input.client.runAgent).not.toHaveBeenCalled();
  expect(dispatch).not.toHaveBeenCalled();
});

it('requires fresh proof during display grace even when an input is retained', async () => {
  const { client, inputReceipt, post } = harness(localStorage);
  const session = (await client.agentTransport?.open('agt_1'))!;
  const retained = session.journal.retain('Keep my draft');
  const input = options();
  const state = input.stateRef.current;
  if (state.status !== 'ready') throw new Error('Expected a ready Agent');
  input.stateRef.current = { ...state, v2: session };
  const verifyInput = vi.fn().mockResolvedValue({ allowed: false });
  const { result } = renderHook(() =>
    useAgentActions({ ...input, client, requireInputProof: true, verifyInput }),
  );

  await act(() => result.current.run('Keep my draft'));

  expect(verifyInput).toHaveBeenCalledOnce();
  expect(inputReceipt).not.toHaveBeenCalled();
  expect(post).not.toHaveBeenCalled();
  expect(session.journal.read()).toEqual(retained);
});

it.each([
  { status: 403, settled: 1 },
  { status: 503, settled: 0 },
])(
  'settles paused-Sandbox observation only on definite refusal ($status)',
  async ({ status, settled }) => {
    const input = options();
    const settle = vi.fn();
    const onPausedDispatch = vi.fn(() => ({ settle, identify: vi.fn() }));
    const verifyInput = vi.fn().mockResolvedValue({ allowed: true, onPausedDispatch });
    const run = vi.mocked(input.client.runAgent).mockImplementationOnce(async () => {
      expect(onPausedDispatch).toHaveBeenCalledOnce();
      throw new ApiError(status, 'Send failed');
    });
    const view = renderHook(() => useAgentActions({ ...input, verifyInput }));
    await act(() => view.result.current.run('Keep my draft'));
    expect(run).toHaveBeenCalledOnce();
    expect(settle).toHaveBeenCalledTimes(settled);
  },
);

it('guards the captured Send callback with current funding after settings or connections settle', async () => {
  const input = options();
  let funding = fundingState('eligible');
  const wrapper = ({ children }: PropsWithChildren) => (
    <SandboxFundingContext value={funding}>{children}</SandboxFundingContext>
  );
  const hook = renderHook(() => useAgentActions(input), { wrapper });
  const send = hook.result.current.run;
  funding = fundingState('restricted');
  hook.rerender();
  const refused = vi.fn();
  await act(() => send('Keep this draft', undefined, undefined, refused));
  expect(refused).toHaveBeenCalledOnce();
  expect(input.client.runAgent).not.toHaveBeenCalled();
});

it.each([402, 503] as const)(
  'keeps the paired funding refusal unconfirmed in the UI and journal (%s)',
  (status) => {
    const refusal = fundingRefusal(status);
    expect(isV2InputRefusal(refusal, 'send')).toBe(true);
    expect(isV2InputRefusal(refusal, 'interrupt')).toBe(false);
    expect(isV2InputRefusal(refusal, 'steer')).toBe(false);
  },
);

it.each(['discovery pending', 'eligible'] as const)(
  'applies a Restart 402 before a second dispatch with %s',
  async (state) => {
    const input = options();
    const ready = input.stateRef.current;
    if (ready.status !== 'ready') throw new Error('Expected a ready Agent');
    input.stateRef.current = {
      ...ready,
      detail: { ...ready.detail, status: 'stopped', restartAvailable: true },
    };
    let allowed = true;
    const reportRefusal = vi.fn((error: unknown) => {
      if (error === refusal) allowed = false;
    });
    const refusal = fundingRefusal();
    const operation = vi.fn().mockRejectedValueOnce(refusal).mockResolvedValue(undefined);
    const client = agentClient({ restartAgent: operation });
    const funding = {
      ...fundingState(state === 'eligible' ? 'eligible' : 'off'),
      canSpend: () => allowed,
      reportRefusal,
    };
    const { result } = renderHook(() => useAgentActions({ ...input, client }), {
      wrapper: ({ children }: PropsWithChildren) => (
        <SandboxFundingContext value={funding}>{children}</SandboxFundingContext>
      ),
    });
    await act(async () => {
      await result.current.restart!();
      await result.current.restart!();
    });
    expect(reportRefusal).toHaveBeenCalledExactlyOnceWith(refusal);
    expect(operation).toHaveBeenCalledOnce();
    expect(allowed).toBe(false);
  },
);

it('does not forward a Restart refusal from the previous owner to the current standing', async () => {
  const input = options();
  const ready = input.stateRef.current;
  if (ready.status !== 'ready') throw new Error('Expected a ready Agent');
  input.stateRef.current = {
    ...ready,
    detail: { ...ready.detail, status: 'stopped', restartAvailable: true },
  };
  const pending = deferred<void>();
  const operation = vi.fn(() => pending.promise);
  const client = agentClient({ restartAgent: operation });
  const firstRefusal = vi.fn();
  const nextRefusal = vi.fn();
  let funding = { ...fundingState('eligible'), reportRefusal: firstRefusal };
  const hook = renderHook(
    (owner: string) => useAgentActions({ ...input, client, options: { viewerId: owner } }),
    {
      initialProps: 'alice',
      wrapper: ({ children }: PropsWithChildren) => (
        <SandboxFundingContext value={funding}>{children}</SandboxFundingContext>
      ),
    },
  );
  let action: Promise<unknown> | undefined;
  act(() => {
    action = hook.result.current.restart!();
  });
  await act(async () => {
    await Promise.resolve();
  });
  expect(operation).toHaveBeenCalledOnce();
  funding = { ...fundingState('eligible'), reportRefusal: nextRefusal };
  hook.rerender('another-owner');
  await act(async () => {
    pending.reject(fundingRefusal());
    await action;
  });
  expect(firstRefusal).not.toHaveBeenCalled();
  expect(nextRefusal).not.toHaveBeenCalled();
});
