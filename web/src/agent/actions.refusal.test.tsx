import { deferred } from '../data/testing/deferred.test-support';
import { SandboxFundingContext } from '../data/sandboxStanding';
import { fundingRefusal, fundingState } from '../test/sandboxFunding';
import type { PropsWithChildren } from 'react';
import { act, renderHook } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { CommandKeys } from '../api/client';
import { createReadRuntime } from '../data/readRuntime';
import { AGENT_DETAIL, AGENT_TRANSCRIPT, agentClient } from '../test/agent';
import { workspaceFixture } from '../test/hierarchy';
import { useAgentActions } from './actions';
import type { AgentActionOptions } from './actionOptions';
import { conversationFromTranscript } from './conversation';
import { LiveAgents } from './live/LiveAgent';

function options(): AgentActionOptions {
  const client = agentClient({ runAgent: vi.fn().mockResolvedValue(undefined) });
  return {
    agentId: 'agt_1',
    client,
    live: new LiveAgents(client, createReadRuntime()).find('agt_1'),
    displayed: { status: 'loading' },
    historyIncomplete: false,
    commandsBlocked: false,
    activeTurn: false,
    inputAvailability: { allowed: true },
    actionAbortRef: { current: undefined },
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
    setRequestRevision: vi.fn(),
    reload: vi.fn(),
    errorMessage: String,
    onIdentityChange: () => false,
    options: { viewerId: 'alice' },
  };
}

it('keeps an approval with the page on which it was pressed', async () => {
  const input = options();
  const view = renderHook((value) => useAgentActions(value), { initialProps: input });
  const { approve } = view.result.current;
  view.rerender({ ...input, inputAvailability: { allowed: false } });
  view.rerender(input);
  await act(() => approve('approval-local', 'allow'));
  expect(input.client.runAgent).not.toHaveBeenCalled();
  expect(input.setPending).not.toHaveBeenCalled();
});

it('sends no approval when a fresh look at the Sandbox says that it takes nothing', async () => {
  const input = options();
  const verifyInput = vi
    .fn()
    .mockResolvedValue({ allowed: false, notice: 'Checking Sandbox status.' });
  const view = renderHook(() => useAgentActions({ ...input, verifyInput }));
  await act(() => view.result.current.approve('approval-local', 'allow'));
  expect(verifyInput).toHaveBeenCalledOnce();
  expect(input.client.runAgent).not.toHaveBeenCalled();
  expect(input.setActionError).toHaveBeenLastCalledWith('Error: Checking Sandbox status.');
});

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
