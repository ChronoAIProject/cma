import { act, cleanup, renderHook } from '@testing-library/react';
import { ApiError, TransportError, createClient } from '@cma/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import * as auth from '../auth/context';
import type { CmaWebClient } from '../api/client';
import { createRestWebClient } from '../api/rest';
import type { DeletionRequest } from '../deletion';
import { forgetDeletion, persistDeletion, restoreDeletions } from '../deletionRecovery';
import { AGENT_DETAIL, agentClient } from '../test/agent';
import { sandboxFixture, workspaceFixture } from '../test/hierarchy';
import { useDeletionNoticeReconciliation } from '../useDeletionNoticeReconciliation';
import { useAcceptedDeletionChecks } from './acceptedDeletionChecks';
import { deferred } from './testing/deferred.test-support';

const request: DeletionRequest = {
  action: { kind: 'delete_sandbox', sandboxId: 'sbx_1' },
  key: 'synthetic-accepted-deletion',
  accepted: true,
};

function setup(
  requests: readonly DeletionRequest[] = [request],
  overrides: Partial<CmaWebClient> = {},
  authorized = true,
  reactStrictMode = false,
) {
  for (const item of requests) persistDeletion('owner', item);
  const readSandbox = vi.fn().mockResolvedValue(sandboxFixture('retiring'));
  const source = agentClient({ readSandbox, ...overrides });
  const props = { viewerId: 'owner', authEpoch: 1, authorized, requests, source };
  const hook = renderHook(
    ({ viewerId, authEpoch, authorized, requests, source }) => {
      const observed = useDeletionNoticeReconciliation(source, viewerId, authEpoch, authorized);
      useAcceptedDeletionChecks(observed.client, viewerId, authEpoch, authorized, requests);
      return observed;
    },
    { initialProps: props, reactStrictMode },
  );
  return { ...hook, props, readSandbox };
}

const advance = (time: number) => act(() => vi.advanceTimersByTimeAsync(time));

function visibility(hidden: boolean) {
  vi.spyOn(document, 'hidden', 'get').mockReturnValue(hidden);
  document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
}

beforeEach(() => {
  localStorage.clear();
  vi.useFakeTimers();
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it.each([
  { name: 'empty queue', requests: [] },
  { name: 'unconfirmed receipt', requests: [{ ...request, accepted: false }] },
])('starts no timers or reads with $name', async ({ requests }) => {
  const { readSandbox } = setup(requests);
  visibility(true);
  visibility(false);
  expect(vi.getTimerCount()).toBe(0);
  await advance(60_000);
  expect(readSandbox).not.toHaveBeenCalled();
});

it('retains a receipt on 404 and caps the retry delay until an authoritative read settles it', async () => {
  const { readSandbox, result } = setup();
  readSandbox.mockRejectedValue(new ApiError(404, 'Synthetic missing detail'));
  for (const [index, delay] of [2000, 3000, 5000, 8000, 10_000, 10_000].entries()) {
    await advance(delay - 1);
    expect(readSandbox).toHaveBeenCalledTimes(index);
    await advance(1);
    expect(readSandbox).toHaveBeenCalledTimes(index + 1);
    expect(restoreDeletions('owner')).toEqual([request]);
  }
  readSandbox.mockResolvedValue(sandboxFixture('retired'));
  await advance(10_000);
  expect(result.current.settlements?.requests).toEqual([request]);
  expect(restoreDeletions('owner')).toEqual([]);
  expect(vi.getTimerCount()).toBe(0);
});

it('pauses while hidden, cancels an in-flight check and wakes on visibility', async () => {
  visibility(true);
  const { readSandbox } = setup();
  await advance(30_000);
  expect(vi.getTimerCount()).toBe(0);
  expect(readSandbox).not.toHaveBeenCalled();

  let finish!: (sandbox: ReturnType<typeof sandboxFixture>) => void;
  readSandbox.mockReturnValueOnce(
    new Promise((resolve) => {
      finish = resolve;
    }),
  );
  visibility(false);
  await advance(2000);
  const signal = readSandbox.mock.calls[0]?.[1]?.signal;
  expect(signal?.aborted).toBe(false);
  visibility(true);
  expect(signal?.aborted).toBe(true);
  finish(sandboxFixture('retired'));
  await advance(30_000);
  expect(readSandbox).toHaveBeenCalledTimes(1);
  expect(restoreDeletions('owner')).toEqual([request]);
  visibility(false);
  await advance(1);
  expect(readSandbox).toHaveBeenCalledTimes(2);
});

it.each([401, 403])('stops further checks on a %i response', async (status) => {
  const other: DeletionRequest = {
    key: 'other-synthetic-deletion',
    accepted: true,
    action: { kind: 'delete_sandbox', sandboxId: 'sbx_other' },
  };
  const { readSandbox, props, rerender, result } = setup([request, other]);
  readSandbox.mockRejectedValue(new ApiError(status, 'Synthetic permission denial'));
  await advance(2000);
  rerender({ ...props, requests: [request, other] });
  visibility(true);
  visibility(false);
  await advance(60_000);
  expect(readSandbox).toHaveBeenCalledTimes(1);
  expect(vi.getTimerCount()).toBe(0);
  expect(result.current.revision).toBe(0);
  expect(restoreDeletions('owner')).toEqual([request, other]);
  readSandbox.mockResolvedValue(sandboxFixture('retired'));
  rerender({ ...props, authEpoch: 2 });
  await advance(2000);
  expect(result.current.settlements?.requests).toEqual([request]);
});

it('exhausts its retry budget even across visibility changes and fresh request arrays', async () => {
  const { readSandbox, props, rerender } = setup();
  for (let second = 0; second < 100; second++) {
    visibility(true);
    visibility(false);
    rerender({ ...props, requests: [request] });
    await advance(1000);
  }
  expect(readSandbox).toHaveBeenCalledTimes(7);
  expect(vi.getTimerCount()).toBe(0);
  expect(restoreDeletions('owner')).toEqual([request]);
});

it('checks visibility again in the queued read before calling the source client', async () => {
  const { readSandbox } = setup();
  await act(async () => {
    vi.advanceTimersByTime(2000);
    vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
  });
  expect(readSandbox).not.toHaveBeenCalled();
  expect(restoreDeletions('owner')).toEqual([request]);
});

it.each(['authorization', 'epoch', 'viewer', 'session', 'source', 'unmount'] as const)(
  'discards a late terminal read after the %s changes',
  async (change) => {
    const session = new AbortController();
    vi.spyOn(auth, 'useSessionReadSignal').mockReturnValue(session.signal);
    const { readSandbox, props, rerender, result, unmount } = setup();
    let finish!: (sandbox: ReturnType<typeof sandboxFixture>) => void;
    readSandbox.mockReturnValueOnce(
      new Promise((resolve) => {
        finish = resolve;
      }),
    );
    await advance(2000);
    const signal = readSandbox.mock.calls[0]?.[1]?.signal;
    expect(signal?.aborted).toBe(false);
    if (change === 'session') session.abort();
    else if (change === 'unmount') unmount();
    else
      rerender({
        ...props,
        authorized: change !== 'authorization',
        authEpoch: change === 'epoch' ? 2 : props.authEpoch,
        viewerId: change === 'viewer' ? 'other-owner' : props.viewerId,
        requests: change === 'viewer' ? [] : props.requests,
        source: change === 'source' ? agentClient() : props.source,
      });
    expect(signal?.aborted).toBe(true);
    finish(sandboxFixture('retired'));
    await advance(0);
    expect(result.current.revision).toBe(0);
    expect(result.current.selectedRetired).toBeUndefined();
    expect(restoreDeletions('owner')).toEqual([request]);
  },
);

it('ignores another viewer’s receipts across visibility and storage events', async () => {
  persistDeletion('other-owner', request);
  const { readSandbox } = setup([]);
  visibility(true);
  visibility(false);
  window.dispatchEvent(new Event('storage'));
  window.dispatchEvent(new Event('focus'));
  await advance(60_000);
  expect(readSandbox).not.toHaveBeenCalled();
  expect(vi.getTimerCount()).toBe(0);
  expect(restoreDeletions('other-owner')).toEqual([request]);
});

it('starts no reads without authorization, even just before a queued send', async () => {
  const { readSandbox, props, rerender } = setup([request], {}, false);
  await advance(5000);
  expect(readSandbox).not.toHaveBeenCalled();
  rerender({ ...props, authorized: true });
  act(() => vi.advanceTimersByTime(2000));
  rerender(props);
  await advance(60_000);
  expect(readSandbox).not.toHaveBeenCalled();
  expect(vi.getTimerCount()).toBe(0);
  expect(restoreDeletions('owner')).toEqual([request]);
});

it.each(['epoch', 'source', 'viewer', 'authorization'] as const)(
  'cancels the scheduled send when %s changes during backoff',
  async (change) => {
    const { readSandbox, props, rerender } = setup();
    await advance(1999);
    const otherRead = vi.fn().mockResolvedValue(sandboxFixture('retiring'));
    rerender({
      ...props,
      authEpoch: change === 'epoch' ? 2 : props.authEpoch,
      source: change === 'source' ? agentClient({ readSandbox: otherRead }) : props.source,
      viewerId: change === 'viewer' ? 'other-owner' : props.viewerId,
      authorized: change !== 'authorization',
    });
    await advance(1);
    expect(readSandbox).not.toHaveBeenCalled();
    expect(otherRead).not.toHaveBeenCalled();
  },
);

it('keeps a 404 unsettled for the current viewer and leaves an identical foreign receipt alone', async () => {
  persistDeletion('other-owner', request);
  const { result, readSandbox } = setup();
  readSandbox.mockRejectedValue(new ApiError(404, 'Synthetic detail unavailable'));
  await advance(2000);
  expect(result.current.revision).toBe(0);
  expect(restoreDeletions('owner')).toEqual([request]);
  expect(restoreDeletions('other-owner')).toEqual([request]);
});

it('requires exact terminal evidence for each of the three target kinds', async () => {
  const workspaceRequest: DeletionRequest = {
    key: 'workspace-deletion',
    accepted: true,
    action: { kind: 'remove_workspace', workspaceId: 'wsp_1' },
  };
  const agentRequest: DeletionRequest = {
    key: 'agent-deletion',
    accepted: true,
    action: { kind: 'delete_agent', agentId: AGENT_DETAIL.id },
    stop: {
      key: 'agent-stop',
      phase: 'accepted',
      sandboxId: AGENT_DETAIL.sandbox.id,
      workspaceId: AGENT_DETAIL.workspace.id,
      worktreeId: AGENT_DETAIL.worktree.id,
    },
  };
  const readWorkspace = vi
    .fn()
    .mockResolvedValue({ ...workspaceFixture(), id: 'other', status: 'removed' });
  const readAgent = vi.fn().mockResolvedValue({ ...AGENT_DETAIL, status: 'deleted' });
  const listSandboxes = vi.fn();
  const deleteSandbox = vi.fn();
  const stopAgent = vi.fn();
  const readAgentEvents = vi.fn();
  const { readSandbox, result } = setup([request, workspaceRequest, agentRequest], {
    readWorkspace,
    readAgent,
    listSandboxes,
    deleteSandbox,
    stopAgent,
    readAgentEvents,
  });
  readSandbox.mockResolvedValue({ ...sandboxFixture('retired'), id: 'other' });
  await advance(2100);
  expect(result.current.revision).toBe(0);
  expect(restoreDeletions('owner')).toHaveLength(3);
  const removed = { ...AGENT_DETAIL.worktree, status: 'removed' };
  readAgent.mockResolvedValue({
    ...AGENT_DETAIL,
    status: 'deleted',
    worktree: { ...removed, id: 'other' },
  });
  await advance(3000);
  expect(result.current.revision).toBe(0);
  readSandbox.mockResolvedValue(sandboxFixture('retired'));
  readWorkspace.mockResolvedValue({ ...workspaceFixture(), status: 'removed' });
  readAgent.mockResolvedValue({ ...AGENT_DETAIL, status: 'deleted', worktree: removed });
  await advance(5000);
  expect(result.current.revision).toBe(3);
  expect(restoreDeletions('owner')).toEqual([]);
  expect(readSandbox).toHaveBeenCalledTimes(3);
  expect(readWorkspace).toHaveBeenCalledTimes(3);
  expect(readAgent).toHaveBeenCalledTimes(3);
  expect(listSandboxes).not.toHaveBeenCalled();
  expect(deleteSandbox).not.toHaveBeenCalled();
  expect(stopAgent).not.toHaveBeenCalled();
  expect(readAgentEvents).not.toHaveBeenCalled();
});

it.each(['replaced', 'ambiguous', 'removed'] as const)(
  'ignores a terminal result when its receipt was %s',
  async (change) => {
    const { readSandbox, result } = setup();
    const read = deferred<ReturnType<typeof sandboxFixture>>();
    readSandbox.mockReturnValue(read.promise);
    await advance(2000);
    if (change !== 'ambiguous') forgetDeletion('owner', request.key);
    const replacement = { ...request, key: 'replacement' };
    if (change !== 'removed') persistDeletion('owner', replacement);
    await act(async () => read.resolve(sandboxFixture('retired')));
    expect(result.current.revision).toBe(0);
    expect(restoreDeletions('owner')).toEqual(
      change === 'ambiguous' ? [request, replacement] : change === 'replaced' ? [replacement] : [],
    );
    await advance(60_000);
    expect(readSandbox).toHaveBeenCalledOnce();
  },
);

it('keeps identical receipt keys and target IDs isolated on viewer change', async () => {
  persistDeletion('other-owner', request);
  const { props, rerender, result, readSandbox } = setup();
  const first = deferred<ReturnType<typeof sandboxFixture>>();
  readSandbox.mockReturnValueOnce(first.promise);
  await advance(2000);
  const firstClient = result.current.client;
  rerender({ ...props, viewerId: 'other-owner' });
  await act(async () => first.resolve(sandboxFixture('retired')));
  expect(result.current.client).not.toBe(firstClient);
  expect(result.current.revision).toBe(0);
  expect(restoreDeletions('other-owner')).toEqual([request]);
  readSandbox.mockResolvedValue(sandboxFixture('retired'));
  await advance(2000);
  expect(readSandbox).toHaveBeenCalledTimes(2);
  expect(result.current.settlements?.viewerId).toBe('other-owner');
  expect(restoreDeletions('other-owner')).toEqual([]);
  expect(restoreDeletions('owner')).toEqual([request]);
});

it('starts a fresh worker read after an epoch change with two UI subscribers still pending', async () => {
  const { readSandbox, result, props, rerender } = setup();
  const old = deferred<ReturnType<typeof sandboxFixture>>();
  readSandbox.mockReturnValueOnce(old.promise);
  const client = result.current.client;
  const a = new AbortController();
  const first = client.readSandbox('sbx_1', { signal: a.signal }).catch(() => undefined);
  const second = client.readSandbox('sbx_1');
  await act(async () => {});
  expect(readSandbox).toHaveBeenCalledOnce();
  const signal = readSandbox.mock.calls[0]?.[1]?.signal;
  rerender({ ...props, authEpoch: 2 });
  a.abort();
  expect(signal?.aborted).toBe(false);
  expect(result.current.client).toBe(client);
  await advance(2000);
  expect(readSandbox).toHaveBeenCalledTimes(2);
  await act(async () => {
    old.resolve(sandboxFixture('retired'));
    await Promise.all([first, second]);
  });
  expect(result.current.revision).toBe(0);
  expect(restoreDeletions('owner')).toEqual([request]);
  readSandbox.mockResolvedValue(sandboxFixture('retired'));
  await advance(3000);
  expect(result.current.revision).toBe(1);
});

it('honors Retry-After across visibility changes and stops when it exceeds the budget', async () => {
  const { readSandbox, result } = setup();
  readSandbox
    .mockRejectedValueOnce(new ApiError(429, 'Synthetic rate limit', undefined, undefined, 12_000))
    .mockRejectedValueOnce(new TransportError('Synthetic network error'))
    .mockRejectedValueOnce(
      new ApiError(503, 'Synthetic unavailable', undefined, undefined, 90_000),
    );
  await advance(2000);
  visibility(true);
  await advance(5000);
  visibility(false);
  await advance(6999);
  expect(readSandbox).toHaveBeenCalledTimes(1);
  await advance(1);
  expect(readSandbox).toHaveBeenCalledTimes(2);
  await advance(5000);
  expect(readSandbox).toHaveBeenCalledTimes(3);
  await advance(120_000);
  expect(readSandbox).toHaveBeenCalledTimes(3);
  expect(vi.getTimerCount()).toBe(0);
  expect(result.current.revision).toBe(0);
  expect(restoreDeletions('owner')).toEqual([request]);
});

it('stops before fetch if authority is revoked while the SDK awaits headers', async () => {
  const headersReady = deferred<undefined>();
  const headers = vi.fn(() => headersReady.promise);
  const fetch = vi.fn();
  const sdk = createClient({ baseUrl: 'https://fixture.invalid', fetch, credential: headers });
  const { props, rerender, result } = setup([request], createRestWebClient(sdk));
  await advance(2000);
  expect(headers).toHaveBeenCalledOnce();
  rerender({ ...props, authorized: false });
  headersReady.resolve(undefined);
  await advance(60_000);
  expect(fetch).not.toHaveBeenCalled();
  expect(result.current.revision).toBe(0);
  expect(vi.getTimerCount()).toBe(0);
});

it('bounds a large worklist and skips ambiguous, malformed and duplicated targets', async () => {
  const large = Array.from({ length: 30 }, (_, index): DeletionRequest => ({
    ...request,
    key: `receipt-${index}`,
    action: { kind: 'delete_sandbox', sandboxId: `sbx_${index}` },
  }));
  const { readSandbox, props, rerender } = setup([
    { ...large[0]!, key: 'conflicting' },
    { ...request, key: 'malformed', action: { kind: 'delete_sandbox', sandboxId: '../invalid' } },
    ...large,
  ]);
  rerender({ ...props, requests: [...props.requests, ...large] });
  await advance(2001);
  expect(readSandbox.mock.calls.map(([id]) => id)).toEqual(['sbx_1', 'sbx_2']);
  await advance(100);
  expect(readSandbox.mock.calls.map(([id]) => id)).toEqual(
    large.slice(1, 9).map(({ key }) => key.replace('receipt-', 'sbx_')),
  );
  expect(restoreDeletions('owner')).toHaveLength(31);
});

it('drops the last timer when its receipt is removed and starts for a newly accepted receipt', async () => {
  const { readSandbox, props, rerender } = setup();
  await advance(1000);
  forgetDeletion('owner', request.key);
  window.dispatchEvent(new Event('storage'));
  expect(vi.getTimerCount()).toBe(0);
  await advance(60_000);
  expect(readSandbox).not.toHaveBeenCalled();
  const next: DeletionRequest = {
    ...request,
    key: 'new-receipt',
    action: { kind: 'delete_sandbox', sandboxId: 'sbx_new' },
  };
  persistDeletion('owner', next);
  rerender({ ...props, requests: [next] });
  await advance(2000);
  expect(readSandbox).toHaveBeenCalledExactlyOnceWith('sbx_new', expect.any(Object));
});

it('keeps one worker across StrictMode and rerenders, then cancels it on unmount', async () => {
  const { readSandbox, props, rerender, result, unmount } = setup([request], {}, true, true);
  expect(vi.getTimerCount()).toBe(1);
  await advance(2000);
  expect(readSandbox).toHaveBeenCalledOnce();
  const client = result.current.client;
  for (let count = 0; count < 10; count++) {
    rerender({ ...props, requests: [request] });
    window.dispatchEvent(new Event('focus'));
  }
  expect(result.current.client).toBe(client);
  expect(vi.getTimerCount()).toBe(1);
  unmount();
  expect(vi.getTimerCount()).toBe(0);
  await advance(60_000);
  expect(readSandbox).toHaveBeenCalledOnce();
});
