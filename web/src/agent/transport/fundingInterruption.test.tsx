import type { PropsWithChildren } from 'react';
import { SandboxFundingContext } from '../../data/sandboxStanding';
import { submitV2Control } from './controls';
import { ApiError } from '@cma/client';
import { act, renderHook, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { useAgentController } from '../controller';
import { FundingDispatchDenied } from '../../data/fundingDispatchDenied';
import { fundingRefusal, fundingState } from '../../test/sandboxFunding';
import { binding, harness, item, json, page } from './controller.fixture';
import { observation } from './controls.fixture';
import { submitV2Interruption } from './interruption';
import { agentTransportJournal } from './journal';

beforeEach(() => sessionStorage.clear());
afterEach(() => {
  vi.restoreAllMocks();
  sessionStorage.clear();
});

function activeHarness(recoveryEnabled = false) {
  const h = harness(sessionStorage, { enabled: recoveryEnabled, delay: () => 0 });
  h.snapshot.mockImplementation(async () =>
    json(page([item(1, { type: 'turn_started', turn_sequence: 1 }, binding)], 1)),
  );
  return h;
}

function fundingResponse(status: 402 | 503) {
  const response = json({ error: fundingRefusal(status).funding }, status);
  if (status === 503) response.headers.set('retry-after', '5');
  return response;
}

it('checks funding after authorization retries until the first interrupt POST', async () => {
  const h = activeHarness(true);
  const { result } = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
  const state = result.current.state;
  if (state.status !== 'ready' || !state.v2) throw new Error('Expected a V2 Agent session');
  const { v2, conversation } = state;
  let allow = true;
  const guard = vi.fn(() => {
    if (!allow) throw new FundingDispatchDenied();
  });
  let failed = false;
  const original = v2.authorizeCancel.bind(v2);
  vi.spyOn(v2, 'authorizeCancel').mockImplementation(async (signal) => {
    if (guard.mock.calls.length === 1 && !failed) {
      failed = true;
      allow = false;
      throw new ApiError(503, 'The first write authorization failed');
    }
    await original(signal);
  });
  await act(async () => {
    await expect(
      submitV2Interruption(
        v2,
        conversation.responseBinding,
        'Keep draft',
        'funding-retry',
        new AbortController().signal,
        guard,
      ),
    ).rejects.toBeInstanceOf(FundingDispatchDenied);
  });
  expect(failed).toBe(true);
  expect(guard).toHaveBeenCalledTimes(2);
  expect(h.interrupt).not.toHaveBeenCalled();
  expect(v2.journal.interruption.read()).toBeNull();
});

it.each([402, 503] as const)(
  'releases ordinary fallback input and notifies its UI on a definitive %s',
  async (status) => {
    const h = activeHarness();
    h.observe.mockResolvedValueOnce(json({ ...observation(), target_active: false }));
    h.post.mockResolvedValueOnce(fundingResponse(status));
    const { result } = renderHook(() => useAgentController(h.client, 'agt_1'));
    await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
    const refused = vi.fn();
    const accepted = vi.fn();
    await act(() =>
      result.current.interruptWithMessage!('Keep this draft', accepted, undefined, refused),
    );
    expect(h.interrupt).not.toHaveBeenCalled();
    expect(h.post).toHaveBeenCalledOnce();
    const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
    expect(journal.read()).toBeNull();
    expect(journal.interruption.read()).toBeNull();
    expect(refused).toHaveBeenCalledOnce();
    expect(accepted).not.toHaveBeenCalled();
  },
);

it.each([402, 503] as const)(
  'keeps the exact paired request unconfirmed on %s and recovery',
  async (status) => {
    const h = activeHarness();
    h.interrupt
      .mockResolvedValueOnce(fundingResponse(status))
      .mockResolvedValueOnce(fundingResponse(status));
    const { result } = renderHook(() => useAgentController(h.client, 'agt_1'));
    await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
    const refused = vi.fn();
    await act(() =>
      result.current.interruptWithMessage!('Keep draft', undefined, undefined, refused),
    );
    const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
    const saved = journal.interruption.read();
    expect(saved).toMatchObject({ receipt: null });
    expect(refused).not.toHaveBeenCalled();
    await act(() => result.current.recoverPending!());
    expect(journal.interruption.read()).toEqual(saved);
    expect(h.interrupt).toHaveBeenCalledTimes(2);
    expect(h.post).not.toHaveBeenCalled();
  },
);
it('recovers a lost interrupt response with the original key after funding is blocked', async () => {
  const h = activeHarness(true);
  const { result } = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
  const state = result.current.state;
  if (state.status !== 'ready' || !state.v2) throw new Error('Expected a V2 Agent session');
  const { v2, conversation } = state;
  let allow = true;
  const guard = vi.fn(() => {
    if (!allow) throw new FundingDispatchDenied();
  });
  h.interrupt.mockImplementationOnce(async () => {
    allow = false;
    throw new TypeError('Lost interrupt response');
  });
  await act(async () => {
    await submitV2Interruption(
      v2,
      conversation.responseBinding,
      'Keep draft',
      'funding-replay',
      new AbortController().signal,
      guard,
    );
  });
  expect(guard).toHaveBeenCalledTimes(2);
  expect(h.interrupt).toHaveBeenCalledTimes(2);
  expect(
    h.interrupt.mock.calls.map(([, init]) => new Headers(init?.headers).get('idempotency-key')),
  ).toEqual(['funding-replay', 'funding-replay']);
});

it.each(['interrupt', 'steer'] as const)(
  'keeps an unsent %s from dispatching during blocked recovery after remount',
  async (mode) => {
    const h = activeHarness();
    let funding = fundingState('eligible');
    const wrapper = ({ children }: PropsWithChildren) => (
      <SandboxFundingContext value={funding}>{children}</SandboxFundingContext>
    );
    const mount = () => renderHook(() => useAgentController(h.client, 'agt_1'), { wrapper });
    const first = mount();
    await waitFor(() => expect(first.result.current.inputAvailability.allowed).toBe(true));
    const state = first.result.current.state;
    if (state.status !== 'ready' || !state.v2) throw new Error('Expected V2 session');
    const { v2, conversation } = state;
    let preflightCompleted = false;
    const authMethod = mode === 'interrupt' ? 'authorizeCancel' : 'authorize';
    const authorize = v2[authMethod].bind(v2);
    vi.spyOn(v2, authMethod).mockImplementation(async (signal) => {
      if (preflightCompleted) throw new ApiError(503, 'Final authorization unavailable');
      await authorize(signal);
    });
    const guard = () => {
      preflightCompleted = true;
    };
    const signal = new AbortController().signal;
    const attempt = () =>
      mode === 'interrupt'
        ? submitV2Interruption(
            v2,
            conversation.responseBinding,
            'Keep draft',
            'held-key',
            signal,
            guard,
          )
        : submitV2Control(
            v2,
            conversation.responseBinding,
            { type: 'steer', text: 'Keep draft' },
            'held-key',
            signal,
            guard,
          );
    await act(async () => {
      await expect(attempt()).rejects.toThrow('Final authorization unavailable');
    });
    expect(h.interrupt).not.toHaveBeenCalled();
    expect(h.control).not.toHaveBeenCalled();
    first.unmount();
    funding = fundingState('restricted');
    const reloaded = mount();
    await waitFor(() => expect(reloaded.result.current.inputAvailability.allowed).toBe(true));
    await act(async () => {
      await reloaded.result.current.recoverPending?.();
    });
    expect(h.interrupt).not.toHaveBeenCalled();
    expect(h.control).not.toHaveBeenCalled();
    const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
    expect(journal.interruption.read()).toBeNull();
    expect(journal.readControl()).toBeNull();
  },
);

it.each(['interrupt', 'steer'] as const)(
  'holds an ambiguous legacy %s until funding permits dispatch',
  async (mode) => {
    const h = activeHarness();
    const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
    journal.select(true);
    const target = { turn_sequence: 1, expected_agent_revision: 10 };
    const text = 'Keep draft';
    const request = { key: 'legacy-pending', responseId: binding.response_id };
    const saved =
      mode === 'interrupt'
        ? journal.interruption.retain({ ...request, receipt: null, body: { ...target, text } })
        : journal.retainControl({
            ...request,
            commandId: null,
            body: { ...target, command: { type: 'steer', text } },
          });
    const post = mode === 'interrupt' ? h.interrupt : h.control;
    expect(post).not.toHaveBeenCalled();

    let funding = fundingState('restricted');
    const { result, rerender } = renderHook(() => useAgentController(h.client, 'agt_1'), {
      wrapper: ({ children }: PropsWithChildren) => (
        <SandboxFundingContext value={funding}>{children}</SandboxFundingContext>
      ),
    });
    await waitFor(() => expect(result.current.pendingControl).toBe(true));
    await act(() => result.current.recoverPending!());
    expect(post).not.toHaveBeenCalled();
    expect(journal.interruption.read() ?? journal.readControl()).toEqual(saved);
    expect(result.current.pendingControl).toBe(true);

    funding = fundingState('eligible');
    rerender();
    await act(() => result.current.recoverPending!());
    expect(post).toHaveBeenCalledOnce();
    const init = post.mock.lastCall?.[1];
    expect(new Headers(init?.headers).get('idempotency-key')).toBe(saved.key);
    expect(JSON.parse(String(init?.body))).toEqual(saved.body);
  },
);

it.each(['interrupt', 'steer'] as const)(
  'recovers a dispatched %s after a lost reply and blocked remount',
  async (mode) => {
    const h = activeHarness();
    const post = mode === 'interrupt' ? h.interrupt : h.control;
    post.mockRejectedValueOnce(new TypeError('Lost reply'));
    let funding = fundingState('eligible');
    const wrapper = ({ children }: PropsWithChildren) => (
      <SandboxFundingContext value={funding}>{children}</SandboxFundingContext>
    );
    const mount = () => renderHook(() => useAgentController(h.client, 'agt_1'), { wrapper });
    const first = mount();
    await waitFor(() => expect(first.result.current.inputAvailability.allowed).toBe(true));
    const submit =
      mode === 'interrupt' ? first.result.current.interruptWithMessage : first.result.current.steer;
    if (!submit) throw new Error('Expected a V2 response action');
    await act(() => submit('Keep draft'));
    expect(post).toHaveBeenCalledOnce();
    const original = post.mock.lastCall?.[1];
    first.unmount();

    funding = fundingState('restricted');
    const reopened = mount();
    await waitFor(() => expect(reopened.result.current.pendingControl).toBe(true));
    await act(() => reopened.result.current.recoverPending!());
    expect(post).toHaveBeenCalledTimes(2);
    const replay = post.mock.lastCall?.[1];
    expect(replay?.body).toEqual(original?.body);
    expect(new Headers(replay?.headers).get('idempotency-key')).toBe(
      new Headers(original?.headers).get('idempotency-key'),
    );
    expect(reopened.result.current.pendingControl).toBe(false);
  },
);

it('forwards a recovery 402 while preserving uncertainty about the dispatched pair', async () => {
  const h = activeHarness();
  const reportRefusal = vi.fn();
  h.interrupt
    .mockRejectedValueOnce(new TypeError('Lost reply'))
    .mockResolvedValueOnce(fundingResponse(402));
  const funding = { ...fundingState('eligible'), reportRefusal };
  const { result } = renderHook(() => useAgentController(h.client, 'agt_1'), {
    wrapper: ({ children }: PropsWithChildren) => (
      <SandboxFundingContext value={funding}>{children}</SandboxFundingContext>
    ),
  });
  await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
  await act(async () => {
    await result.current.interruptWithMessage?.('Keep draft');
  });
  const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
  const retained = journal.interruption.read();
  expect(retained?.receipt).toBeNull();
  reportRefusal.mockClear();
  await act(async () => {
    await result.current.recoverPending?.();
  });
  expect(reportRefusal).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ status: 402 }));
  expect(journal.interruption.read()).toEqual(retained);
});

it('keeps a confirmed-abort Send pending until an explicit retry is eligible', async () => {
  const h = activeHarness();
  h.post.mockResolvedValueOnce(
    json(
      {
        error: {
          type: 'invalid_request_error',
          code: 'agent_command_admission_aborted',
          message: 'Admission aborted.',
          param: null,
        },
      },
      409,
    ),
  );
  let funding = fundingState('eligible');
  const { result, rerender } = renderHook(() => useAgentController(h.client, 'agt_1'), {
    wrapper: ({ children }: PropsWithChildren) => (
      <SandboxFundingContext value={funding}>{children}</SandboxFundingContext>
    ),
  });
  await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
  await act(async () => {
    await result.current.send('Keep draft', vi.fn());
  });
  const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
  const retained = journal.read();
  expect(retained).toMatchObject({ state: 'pending' });
  funding = fundingState('restricted');
  rerender();
  const receiptLookupsBeforeRecovery = h.inputReceipt.mock.calls.length;
  await act(async () => {
    await result.current.recoverPending?.();
  });
  expect(h.inputReceipt).toHaveBeenCalledTimes(receiptLookupsBeforeRecovery + 1);
  expect(new Headers(h.inputReceipt.mock.lastCall?.[0]?.headers).get('idempotency-key')).toBe(
    retained?.key,
  );
  expect(h.post).toHaveBeenCalledOnce();
  expect(journal.read()).toEqual(retained);
  funding = fundingState('eligible');
  rerender();
  await act(async () => {
    await result.current.recoverPending?.();
  });
  expect(h.post).toHaveBeenCalledTimes(2);
  expect(
    h.post.mock.calls.map(([init]) => new Headers(init?.headers).get('idempotency-key')),
  ).toEqual([retained?.key, retained?.key]);
  expect(journal.read()).toMatchObject({ state: 'accepted', key: retained?.key });
});
