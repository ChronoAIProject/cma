import { ApiError } from '@cma/client';
import { act, renderHook, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { useAgentController } from '../controller';
import { FundingDispatchDenied } from '../../data/fundingDispatchDenied';
import { fundingRefusal } from '../../test/sandboxFunding';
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
