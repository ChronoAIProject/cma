import { act, renderHook } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { connectionClient, type ConnectionReport } from '../connections/client';
import { deferred } from '../data/testing/deferred.test-support';
import { useScopeConnections } from './scopeConnections';

const ready: ConnectionReport = {
  owner: 'owner',
  ready: true,
  checked_at: '2026-10-15T00:00:00Z',
  services: [],
};

afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});

it('rechecks the selected scope before approval after the connection wizard returns', async () => {
  vi.useFakeTimers();
  const check = vi.spyOn(connectionClient, 'check').mockResolvedValue({ ...ready, ready: false });
  const { result } = renderHook(() =>
    useScopeConnections('agent-one', 'owner', ['documents'], true),
  );
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(result.current.needsConnection).toBe(true);

  act(() => result.current.connected(ready));
  expect(result.current.ready).toBe(false);
  await act(() => vi.advanceTimersByTimeAsync(100));
  expect(check).toHaveBeenCalledTimes(2);
  expect(result.current.needsConnection).toBe(true);
  expect(result.current.ready).toBe(false);
});

it('waits for a post-connection read when a preflight was already in flight', async () => {
  vi.useFakeTimers();
  const previous = deferred<ConnectionReport>();
  const afterConnection = deferred<ConnectionReport>();
  const check = vi
    .spyOn(connectionClient, 'check')
    .mockReturnValueOnce(previous.promise)
    .mockReturnValueOnce(afterConnection.promise);
  const { result } = renderHook(() =>
    useScopeConnections('agent-one', 'owner', ['documents'], true),
  );
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(check).toHaveBeenCalledTimes(1);

  act(() => result.current.connected(ready));
  await act(async () => previous.resolve(ready));
  expect(result.current.ready).toBe(false);
  await act(() => vi.advanceTimersByTimeAsync(100));
  expect(check).toHaveBeenCalledTimes(2);
  await act(async () => afterConnection.resolve(ready));
  expect(result.current.ready).toBe(true);
});
