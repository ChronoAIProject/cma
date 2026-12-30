import { act, renderHook, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { ApiError } from '@cma/client';
import { connectionReadWait, readWithConnectionCooldown } from './readCooldown';
import { ConnectionFailure, connectionClient, type ConnectionReport } from './client';
import { useAgentConnectionReadiness } from '../agent/connectionReadiness';

let now = 0;
const signal = () => new AbortController().signal;
const ready: ConnectionReport = {
  owner: 'alice',
  ready: true,
  checked_at: '2026-11-13T00:00:00Z',
  services: [],
};
beforeEach(() => {
  now = 0;
  vi.spyOn(performance, 'now').mockImplementation(() => now);
  vi.spyOn(Math, 'random').mockReturnValue(0);
});
afterEach(() => vi.restoreAllMocks());

it('does not cache successful readiness or authorization', async () => {
  const read = vi.fn().mockResolvedValue(ready);
  const context = {};
  await expect(readWithConnectionCooldown(context, 'alice', signal(), read)).resolves.toBe(ready);
  await expect(readWithConnectionCooldown(context, 'alice', signal(), read)).resolves.toBe(ready);
  expect(read).toHaveBeenCalledTimes(2);
});

it('retains a server deadline longer than the local cap across repeated retry attempts', async () => {
  const context = {};
  const error = new ConnectionFailure(429, 'rate_limited', 45000);
  const read = vi.fn().mockRejectedValueOnce(error).mockResolvedValue(ready);
  await expect(readWithConnectionCooldown(context, 'alice', signal(), read)).rejects.toBe(error);
  for (now of [1, 1000, 30000, 44999])
    await expect(readWithConnectionCooldown(context, 'alice', signal(), read)).rejects.toBe(error);
  expect(read).toHaveBeenCalledOnce();
  now = 45000;
  await expect(readWithConnectionCooldown(context, 'alice', signal(), read)).resolves.toBe(ready);
  expect(read).toHaveBeenCalledTimes(2);
});

it('does not share a failed owner or client scope with a new one', async () => {
  const context = {};
  const error = new ConnectionFailure(429, undefined, 45000);
  const read = vi.fn().mockRejectedValueOnce(error).mockResolvedValue(ready);
  await expect(readWithConnectionCooldown(context, 'alice', signal(), read)).rejects.toBe(error);
  await readWithConnectionCooldown({}, 'alice', signal(), read);
  await readWithConnectionCooldown(context, 'bob', signal(), read);
  expect(read).toHaveBeenCalledTimes(3);
});

it('preserves the longest overlapping deadline, even if an older request succeeds', async () => {
  const context = {};
  let finish!: (value: ConnectionReport) => void;
  const older = readWithConnectionCooldown(
    context,
    'alice',
    signal(),
    () =>
      new Promise<ConnectionReport>((resolve) => {
        finish = resolve;
      }),
  );
  const error = new ConnectionFailure(429, undefined, 45000);
  await expect(
    readWithConnectionCooldown(context, 'alice', signal(), async () => {
      throw error;
    }),
  ).rejects.toBe(error);
  finish(ready);
  await older;
  const read = vi.fn().mockResolvedValue(ready);
  now = 1000;
  await expect(readWithConnectionCooldown(context, 'alice', signal(), read)).rejects.toBe(error);
  expect(read).not.toHaveBeenCalled();
});

it('does not retain cancellation or permanent access refusal as a retryable observation', async () => {
  const context = {};
  const request = new AbortController();
  request.abort();
  const read = vi.fn().mockResolvedValue(ready);
  await expect(
    readWithConnectionCooldown(context, 'alice', request.signal, read),
  ).rejects.toMatchObject({ name: 'AbortError' });
  expect(read).not.toHaveBeenCalled();
  await expect(
    readWithConnectionCooldown(context, 'alice', signal(), async () => {
      throw new ApiError(403, 'Refused');
    }),
  ).rejects.toMatchObject({ status: 403 });
  await expect(readWithConnectionCooldown(context, 'alice', signal(), read)).resolves.toBe(ready);
});

it('keeps the deadline across remounts and allows a manual retry after it expires', async () => {
  const context = {};
  const check = vi
    .spyOn(connectionClient, 'check')
    .mockRejectedValueOnce(new ConnectionFailure(429, 'rate_limited', 45000))
    .mockResolvedValue(ready);
  const mount = () =>
    renderHook(() => useAgentConnectionReadiness('agt_1', 'alice', context, true));
  const first = mount();
  await waitFor(() => expect(first.result.current.error).toBeTruthy());
  act(() => first.result.current.retry());
  expect(first.result.current.retryScheduled).toBe(true);
  first.unmount();
  const next = mount();
  await waitFor(() => expect(next.result.current.error).toBeTruthy());
  expect(next.result.current.retryScheduled).toBe(false);
  expect(check).toHaveBeenCalledOnce();
  now = 45000;
  act(() => next.result.current.retry());
  await waitFor(() => expect(next.result.current.verified).toEqual(ready));
  expect(check).toHaveBeenCalledTimes(2);
});

it('runs a single requested retry at the original deadline', async () => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
  try {
    const check = vi
      .spyOn(connectionClient, 'check')
      .mockRejectedValueOnce(new ConnectionFailure(429, 'rate_limited', 5000))
      .mockResolvedValue(ready);
    const context = {};
    const view = renderHook(() => useAgentConnectionReadiness('agt_1', 'alice', context, true));
    await act(async () => undefined);
    expect(view.result.current.error).toBeTruthy();
    await act(async () => {
      view.result.current.retry();
      view.result.current.retry();
    });
    expect(view.result.current.retryScheduled).toBe(true);
    expect(check).toHaveBeenCalledOnce();
    now = 4999;
    await act(() => vi.advanceTimersByTimeAsync(4999));
    expect(check).toHaveBeenCalledOnce();
    now = 5000;
    await act(() => vi.advanceTimersByTimeAsync(1));
    expect(check).toHaveBeenCalledTimes(2);
    expect(view.result.current.verified).toEqual(ready);
    expect(view.result.current.retryScheduled).toBe(false);
    view.unmount();
  } finally {
    vi.useRealTimers();
  }
});

const refuse = (context: object, owner: string, retryAfterMs?: number) => {
  const error = new ConnectionFailure(503, undefined, retryAfterMs);
  return readWithConnectionCooldown(context, owner, signal(), () => Promise.reject(error)).catch(
    (thrown: unknown) => (thrown === error ? error : 'deferred'),
  );
};
const passes = (context: object, owner: string) =>
  readWithConnectionCooldown(context, owner, signal(), async () => true).catch(() => false);

it('counts failures across passed deadlines and starts over after a success', async () => {
  const context = {};
  for (const wait of [1000, 2000, 4000]) {
    await refuse(context, 'alice');
    now += wait - 1;
    expect(connectionReadWait(context, 'alice')).toBe(1);
    now += 1;
    expect(connectionReadWait(context, 'alice')).toBe(0);
  }
  await expect(passes(context, 'alice')).resolves.toBe(true);
  await refuse(context, 'alice');
  expect(connectionReadWait(context, 'alice')).toBe(1000);
});

it('counts overlapping failures and defers with the latest of equal refusals', async () => {
  const context = {};
  const overlapping = await Promise.all([
    refuse(context, 'alice', 8000),
    refuse(context, 'alice', 8000),
    refuse(context, 'alice', 1000),
  ]);
  await expect(
    readWithConnectionCooldown(context, 'alice', signal(), async () => ready),
  ).rejects.toBe(overlapping[1]);
  now = 8000;
  await refuse(context, 'alice');
  expect(connectionReadWait(context, 'alice')).toBe(8000);
});

it("drops the previous owner's cooldown once another owner reads", async () => {
  const context = {};
  await refuse(context, 'alice', 45_000);
  expect(connectionReadWait(context, 'bob')).toBe(0);
  expect(connectionReadWait(context, 'alice')).toBe(45_000);
  await expect(passes(context, 'bob')).resolves.toBe(true);
  await expect(passes(context, 'alice')).resolves.toBe(true);
});
