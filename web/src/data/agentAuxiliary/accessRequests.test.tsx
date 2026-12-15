import { QueryClientProvider } from '@tanstack/react-query';
import { act, renderHook } from '@testing-library/react';
import type { ReactNode } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import {
  accessRequests,
  AgentAccessError,
  type AgentAccessRequest,
} from '../../agent/accessRequests';
import { createQueryClient } from '../queryClient';
import { deferred } from '../testing/deferred.test-support';
import { useAccessRequests } from './accessRequests';

const pending: AgentAccessRequest = {
  id: 'request-one',
  agent_id: 'agent-one',
  status: 'pending',
  services: ['documents'],
  reason: 'Read the selected document.',
};

afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});

it('keeps an accepted approval after a stale list reply and remount', async () => {
  vi.useFakeTimers();
  const oldRead = deferred<readonly AgentAccessRequest[]>();
  const replacementRead = deferred<readonly AgentAccessRequest[]>();
  const decided = { ...pending, status: 'applying' } satisfies AgentAccessRequest;
  const list = vi
    .spyOn(accessRequests, 'list')
    .mockResolvedValueOnce([pending])
    .mockReturnValueOnce(oldRead.promise)
    .mockReturnValue(replacementRead.promise);
  const client = createQueryClient();
  const mount = () =>
    renderHook(() => useAccessRequests('agent-one', 'owner', true, false, 0), {
      wrapper: ({ children }: { children: ReactNode }) => (
        <QueryClientProvider client={client}>{children}</QueryClientProvider>
      ),
    });
  const { result, unmount } = mount();

  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(result.current.requests).toEqual([pending]);
  await act(() => vi.advanceTimersByTimeAsync(2_000));
  expect(list).toHaveBeenCalledTimes(2);

  act(() => result.current.update(decided));
  expect(result.current.requests).toEqual([decided]);
  await act(async () => oldRead.resolve([pending]));
  expect(result.current.requests).toEqual([decided]);

  unmount();
  const returned = mount();
  act(() => returned.result.current.refresh());
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(list).toHaveBeenCalledTimes(3);
  expect(returned.result.current.requests).toEqual([decided]);
  await act(async () => replacementRead.resolve([pending]));
  expect(returned.result.current.requests).toEqual([decided]);
});

it('keeps a verified outcome when an earlier decision response arrives after the observer', async () => {
  vi.useFakeTimers();
  const notified = { ...pending, status: 'succeeded' } satisfies AgentAccessRequest;
  vi.spyOn(accessRequests, 'list').mockResolvedValueOnce([pending]).mockResolvedValue([notified]);
  const { result } = renderHook(() => useAccessRequests('agent-one', 'owner', true, false, 0));

  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(result.current.requests).toEqual([pending]);
  await act(() => vi.advanceTimersByTimeAsync(2_000));
  expect(result.current.requests).toEqual([notified]);

  act(() => result.current.update({ ...pending, status: 'applying' }));
  expect(result.current.requests).toEqual([notified]);
  act(() => result.current.update({ ...pending, status: 'denied' }));
  expect(result.current.requests).toEqual([notified]);
});

it('records a decision while preserving the list retry deadline', async () => {
  vi.useFakeTimers();
  const decided = { ...pending, status: 'applying' } satisfies AgentAccessRequest;
  const list = vi
    .spyOn(accessRequests, 'list')
    .mockResolvedValueOnce([pending])
    .mockRejectedValueOnce(new AgentAccessError(503, 'Try again later', 30_000))
    .mockResolvedValue([pending]);
  const { result } = renderHook(() => useAccessRequests('agent-one', 'owner', true, false, 0));

  await act(() => vi.advanceTimersByTimeAsync(0));
  await act(() => vi.advanceTimersByTimeAsync(2_000));
  expect(result.current.error).toBe('unavailable');

  act(() => {
    result.current.update(decided);
    result.current.refresh();
  });
  expect(result.current.requests).toEqual([decided]);
  await act(() => vi.advanceTimersByTimeAsync(50));
  expect(list).toHaveBeenCalledTimes(2);
  await act(() => vi.advanceTimersByTimeAsync(29_949));
  expect(list).toHaveBeenCalledTimes(2);
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(list).toHaveBeenCalledTimes(3);
  expect(result.current.requests).toEqual([decided]);
});
