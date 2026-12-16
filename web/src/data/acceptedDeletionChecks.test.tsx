import { focusManager } from '@tanstack/react-query';
import { act, cleanup } from '@testing-library/react';
import { ApiError, TransportError, createClient } from '@cma/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import * as auth from '../auth/context';
import type { CmaWebClient } from '../api/client';
import { createRestWebClient } from '../api/rest';
import type { DeletionRequest } from '../deletion';
import { forgetDeletion, persistDeletion, restoreDeletions } from '../deletionRecovery';
import { AGENT_DETAIL, agentClient } from '../test/agent';
import { sandboxFixture, workspaceFixture } from '../test/hierarchy';
import { renderHookWithQueryClient } from '../test/query';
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
  const hook = renderHookWithQueryClient(
    ({ viewerId, authEpoch, authorized, requests, source }) => {
      const observed = useDeletionNoticeReconciliation(source, viewerId, authEpoch, authorized);
      useAcceptedDeletionChecks(
        observed.client,
        viewerId,
        authorized ? authEpoch : undefined,
        requests,
      );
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
  vi.restoreAllMocks();
  focusManager.setFocused(undefined);
  vi.useRealTimers();
});

it.each([
  { name: 'empty queue', requests: [] },
  { name: 'unconfirmed receipt', requests: [{ ...request, accepted: false }] },
])('starts no timers or reads with $name', async ({ requests }) => {
  persistDeletion('other-owner', request);
  const { readSandbox } = setup(requests);
  window.dispatchEvent(new Event('storage'));
  visibility(true);
  visibility(false);
  expect(vi.getTimerCount()).toBe(0);
  await advance(60_000);
  expect(readSandbox).not.toHaveBeenCalled();
  expect(restoreDeletions('other-owner')).toEqual([request]);
});

it('releases pending timers while hidden and preserves the original first deadline', async () => {
  const { readSandbox } = setup();
  await advance(1000);
  visibility(true);
  expect(vi.getTimerCount()).toBe(0);
  await advance(500);
  visibility(false);
  await advance(499);
  expect(readSandbox).not.toHaveBeenCalled();
  await advance(1);
  expect(readSandbox).toHaveBeenCalledOnce();
});

it('pauses while hidden, cancels an in-flight check and wakes on visibility', async () => {
  vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
  const { readSandbox } = setup();
  visibility(true);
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
  await advance(3000);
  expect(readSandbox).toHaveBeenCalledTimes(2);
});

it('pauses checks until the account is verified again after a 401', async () => {
  const other: DeletionRequest = {
    key: 'other-synthetic-deletion',
    accepted: true,
    action: { kind: 'delete_sandbox', sandboxId: 'sbx_other' },
  };
  const { readSandbox, props, rerender, result } = setup([request, other]);
  readSandbox.mockRejectedValue(new ApiError(401, 'Synthetic permission denial'));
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

it.each([403, 404])('stops only the affected receipt after a %i', async (status) => {
  const other: DeletionRequest = {
    key: 'other-synthetic-deletion',
    accepted: true,
    action: { kind: 'delete_sandbox', sandboxId: 'sbx_other' },
  };
  const readSandbox = vi.fn(async (id: string) => {
    if (id === 'sbx_1') throw new ApiError(status, 'Synthetic permission denial');
    return { ...sandboxFixture('retired'), id };
  });
  const { props, rerender, result } = setup([request, other], { readSandbox });
  await advance(2000);
  expect(result.current.settlements?.requests).toEqual([other]);
  expect(restoreDeletions('owner')).toEqual([{ ...request, checkUnavailable: status }]);
  rerender({ ...props, authEpoch: 2 });
  visibility(true);
  visibility(false);
  await advance(60_000);
  expect(readSandbox.mock.calls).toEqual([
    ['sbx_1', expect.anything()],
    ['sbx_other', expect.anything()],
  ]);
});

it('uses the exact five delays across rerenders and gives a replacement receipt a new check', async () => {
  const { readSandbox, props, rerender, result } = setup();
  readSandbox.mockRejectedValue(new ApiError(503, 'Synthetic temporary failure'));
  for (const [index, delay] of [2000, 3000, 5000, 8000, 10_000].entries()) {
    visibility(true);
    visibility(false);
    rerender({ ...props, requests: [request] });
    await advance(delay - 1);
    expect(readSandbox).toHaveBeenCalledTimes(index);
    await advance(1);
    expect(readSandbox).toHaveBeenCalledTimes(index + 1);
  }
  await advance(60_000);
  expect(readSandbox).toHaveBeenCalledTimes(5);
  expect(result.current.revision).toBe(0);
  expect(restoreDeletions('owner')).toEqual([request]);
  expect(vi.getTimerCount()).toBe(0);

  forgetDeletion('owner', request.key);
  const replacement = { ...request, key: 'replacement-after-exhaustion' };
  persistDeletion('owner', replacement);
  readSandbox.mockResolvedValue(sandboxFixture('retired'));
  rerender({ ...props, requests: [replacement] });
  await advance(2000);
  expect(result.current.settlements?.requests).toEqual([replacement]);
  expect(restoreDeletions('owner')).toEqual([]);
  expect(readSandbox).toHaveBeenCalledTimes(6);
  expect(vi.getTimerCount()).toBe(0);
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
  await advance(2000);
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

it('checks a large worklist serially, skips invalid receipts and reaches the retired ninth target', async () => {
  const receipts = Array.from({ length: 10 }, (_, index): DeletionRequest => ({
    ...request,
    key: `receipt-${index}`,
    action: { kind: 'delete_sandbox', sandboxId: `sbx_${index}` },
  }));
  const { readSandbox, props, rerender, result } = setup([
    { ...receipts[0]!, key: 'conflicting' },
    { ...request, key: 'malformed', action: { kind: 'delete_sandbox', sandboxId: '../invalid' } },
    ...receipts,
  ]);
  rerender({ ...props, requests: [...props.requests, ...receipts] });
  const pending = deferred<ReturnType<typeof sandboxFixture>>();
  readSandbox.mockImplementation(async (id) => ({
    ...sandboxFixture(id === 'sbx_9' ? 'retired' : 'retiring'),
    id,
  }));
  readSandbox.mockReturnValueOnce(pending.promise);
  await advance(2200);
  expect(readSandbox.mock.calls.map(([id]) => id)).toEqual(['sbx_1']);
  await act(async () => pending.resolve(sandboxFixture('retiring')));
  expect(readSandbox.mock.calls.map(([id]) => id)).toEqual(
    Array.from({ length: 9 }, (_, index) => `sbx_${index + 1}`),
  );
  expect(result.current.settlements?.requests).toEqual([receipts[9]]);
});

it('starts on first acceptance after mount and ignores a receipt removed during a wait', async () => {
  const { readSandbox, props, rerender } = setup([]);
  persistDeletion('owner', request);
  rerender({ ...props, requests: [request] });
  await advance(2000);
  expect(readSandbox).toHaveBeenCalledOnce();
  forgetDeletion('owner', request.key);
  await advance(60_000);
  expect(readSandbox).toHaveBeenCalledOnce();
  expect(vi.getTimerCount()).toBe(0);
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
