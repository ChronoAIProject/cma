import { ApiError, ProtocolError, TimeoutError, TransportError } from '@cma/client';
import { act } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import type { CmaWebClient } from '../api/client';
import { deferred } from '../data/testing/deferred.test-support';
import { AGENT_DETAIL, agentClient } from '../test/agent';
import { sandboxFixture } from '../test/hierarchy';
import { renderHookWithQueryClient } from '../test/query';
import type { SelectedRetiredAgent } from '../useDeletionNoticeReconciliation';
import { useConfirmedRetirement } from './retiredPresentation';

const parent = { ...sandboxFixture('retired'), owner: 'viewer' };
const candidate: SelectedRetiredAgent = {
  detail: { ...AGENT_DETAIL, sandbox: { ...AGENT_DETAIL.sandbox, status: 'retired' } },
  viewerId: 'viewer',
  authEpoch: 1,
};

afterEach(() => vi.useRealTimers());
const tick = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

async function confirm() {
  vi.useFakeTimers();
  const read = vi.fn<CmaWebClient['readSandbox']>().mockResolvedValue(parent);
  const client = agentClient({ readSandbox: read });
  const hook = renderHookWithQueryClient(
    ({ client, candidate }) => useConfirmedRetirement(client, candidate),
    { initialProps: { client, candidate } },
  );
  await act(async () => {});
  expect(hook.result.current).toEqual({ selectedRetired: candidate, retirementPending: false });
  return { ...hook, read, client };
}

it.each([
  new ApiError(503, 'Unavailable'),
  new TransportError('Disconnected'),
  new TimeoutError(15_000),
])(
  'retains a matching retired proof only until its original deadline after %s',
  async (failure) => {
    const { result, read } = await confirm();
    read.mockRejectedValueOnce(failure);
    await tick(30_000);
    expect(read).toHaveBeenCalledTimes(2);
    expect(result.current).toEqual({ selectedRetired: candidate, retirementPending: false });
    await tick(24_999);
    expect(result.current.selectedRetired).toBe(candidate);
    await tick(1);
    expect(result.current).toEqual({ selectedRetired: undefined, retirementPending: true });
    await tick(5000);
    expect(read).toHaveBeenCalledTimes(3);
    expect(result.current).toEqual({ selectedRetired: candidate, retirementPending: false });
  },
);

it('expires the original proof while its replacement is still pending', async () => {
  const { result, read, rerender, client } = await confirm();
  const held = deferred<typeof parent>();
  read.mockImplementationOnce(() => held.promise);
  await tick(30_000);
  expect(read).toHaveBeenCalledTimes(2);
  // Move past the lease before the pending request's timeout is delivered.
  vi.setSystemTime(Date.now() + 25_001);
  rerender({ client, candidate });
  expect(read).toHaveBeenCalledTimes(2);
  expect(result.current.selectedRetired).toBeUndefined();
});

it.each([
  new ApiError(401, 'Refused'),
  new ApiError(403, 'Refused'),
  new ApiError(404, 'Refused'),
  new ApiError(410, 'Gone'),
  new ProtocolError('Malformed response'),
])('evicts a confirmed retirement on %s', async (failure) => {
  const { result, read } = await confirm();
  read.mockRejectedValueOnce(failure);
  await tick(30_000);
  expect(read).toHaveBeenCalledTimes(2);
  expect(result.current).toEqual({ selectedRetired: undefined, retirementPending: true });
});

it.each([
  ['different parent', { ...parent, id: 'sbx_other' }],
  ['different owner', { ...parent, owner: 'other-viewer' }],
  ['active parent', { ...parent, status: 'active' as const }],
] as const)('withdraws the witness for a %s', async (_reason, response) => {
  const { result, read } = await confirm();
  read.mockResolvedValueOnce(response);
  await tick(30_000);
  expect(read).toHaveBeenCalledTimes(2);
  expect(result.current.selectedRetired).toBeUndefined();
});

it.each(['client', 'viewer', 'epoch', 'Sandbox'] as const)(
  'withdraws the former proof and ignores a late read after a %s change',
  async (scope) => {
    const { result, read, rerender, client } = await confirm();
    const late = deferred<typeof parent>();
    read.mockImplementation(() => late.promise);
    await tick(30_000);
    const oldSignal = read.mock.calls[1]?.[1]?.signal;
    expect(oldSignal?.aborted).toBe(false);
    const replacement = {
      ...candidate,
      viewerId: scope === 'viewer' ? 'other-viewer' : candidate.viewerId,
      authEpoch: scope === 'epoch' ? 2 : candidate.authEpoch,
      detail:
        scope === 'Sandbox'
          ? { ...candidate.detail, sandbox: { ...candidate.detail.sandbox, id: 'sbx_other' } }
          : candidate.detail,
    };
    const newRead = vi.fn<CmaWebClient['readSandbox']>(() => new Promise(() => {}));
    if (scope !== 'client') read.mockImplementation(newRead);
    rerender({
      client: scope === 'client' ? agentClient({ readSandbox: newRead }) : client,
      candidate: replacement,
    });
    await act(async () => {});
    expect(oldSignal?.aborted).toBe(true);
    expect(result.current).toEqual({ selectedRetired: undefined, retirementPending: true });
    await act(async () => late.resolve(parent));
    expect(result.current.selectedRetired).toBeUndefined();
    expect(newRead).toHaveBeenCalledOnce();
  },
);
