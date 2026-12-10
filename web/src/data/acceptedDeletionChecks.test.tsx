import { act, cleanup, renderHook } from '@testing-library/react';
import { ApiError } from '@cma/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import * as auth from '../auth/context';
import type { DeletionRequest } from '../deletion';
import { persistDeletion, restoreDeletions } from '../deletionRecovery';
import { agentClient } from '../test/agent';
import { sandboxFixture } from '../test/hierarchy';
import { useDeletionNoticeReconciliation } from '../useDeletionNoticeReconciliation';
import { useAcceptedDeletionChecks } from './acceptedDeletionChecks';

const request: DeletionRequest = {
  action: { kind: 'delete_sandbox', sandboxId: 'sbx_1' },
  key: 'synthetic-accepted-deletion',
  accepted: true,
};

function setup(requests: readonly DeletionRequest[] = [request]) {
  for (const item of requests) persistDeletion('owner', item);
  const readSandbox = vi.fn().mockResolvedValue(sandboxFixture('retiring'));
  const source = agentClient({ readSandbox });
  const props = { viewerId: 'owner', authEpoch: 1, authorized: true, requests };
  const hook = renderHook(
    ({ viewerId, authEpoch, authorized, requests }) => {
      const { client, settlements } = useDeletionNoticeReconciliation(
        source,
        viewerId,
        authEpoch,
        authorized,
      );
      useAcceptedDeletionChecks(client, viewerId, authEpoch, authorized, requests);
      return settlements;
    },
    { initialProps: props },
  );
  return { ...hook, props, readSandbox };
}

const advance = (time: number) => act(() => vi.advanceTimersByTimeAsync(time));

function visibility(hidden: boolean) {
  vi.spyOn(document, 'hidden', 'get').mockReturnValue(hidden);
  document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
}

beforeEach(() => vi.useFakeTimers());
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
  expect(result.current?.requests).toEqual([request]);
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
  await advance(0);
  const signal = readSandbox.mock.calls[0]?.[1]?.signal;
  expect(signal?.aborted).toBe(false);
  visibility(true);
  expect(signal?.aborted).toBe(true);
  finish(sandboxFixture('retired'));
  await advance(30_000);
  expect(readSandbox).toHaveBeenCalledTimes(1);
  expect(restoreDeletions('owner')).toEqual([request]);
  visibility(false);
  await advance(0);
  expect(readSandbox).toHaveBeenCalledTimes(2);
});

it.each([401, 403])('stops further checks on a %i response', async (status) => {
  const other: DeletionRequest = {
    key: 'other-synthetic-deletion',
    accepted: true,
    action: { kind: 'delete_sandbox', sandboxId: 'sbx_other' },
  };
  const { readSandbox, props, rerender } = setup([request, other]);
  readSandbox.mockRejectedValue(new ApiError(status, 'Synthetic permission denial'));
  await advance(2000);
  rerender({ ...props, requests: [request, other] });
  visibility(true);
  visibility(false);
  await advance(60_000);
  expect(readSandbox).toHaveBeenCalledTimes(1);
  expect(vi.getTimerCount()).toBe(0);
  expect(restoreDeletions('owner')).toEqual([request, other]);
});

it.each(['authorization', 'epoch', 'viewer', 'session'] as const)(
  'discards a late terminal read after the %s changes',
  async (change) => {
    const session = new AbortController();
    vi.spyOn(auth, 'useSessionReadSignal').mockReturnValue(session.signal);
    const { readSandbox, props, rerender, result } = setup();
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
    else
      rerender({
        ...props,
        authorized: change !== 'authorization',
        authEpoch: change === 'epoch' ? 2 : props.authEpoch,
        viewerId: change === 'viewer' ? 'other-owner' : props.viewerId,
        requests: change === 'viewer' ? [] : props.requests,
      });
    expect(signal?.aborted).toBe(true);
    finish(sandboxFixture('retired'));
    await advance(0);
    expect(result.current).toBeUndefined();
    expect(restoreDeletions('owner')).toEqual([request]);
  },
);
