import { act, renderHook } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { accessRequests, type AgentAccessRequest } from '../../agent/accessRequests';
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

it('does not reopen review when a list read started before the decision returns pending', async () => {
  vi.useFakeTimers();
  const oldRead = deferred<readonly AgentAccessRequest[]>();
  const decided = { ...pending, status: 'applying' } satisfies AgentAccessRequest;
  const list = vi
    .spyOn(accessRequests, 'list')
    .mockResolvedValueOnce([pending])
    .mockReturnValueOnce(oldRead.promise)
    .mockResolvedValue([decided]);
  const { result } = renderHook(() => useAccessRequests('agent-one', 'owner', true, false, 0));

  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(result.current.requests).toEqual([pending]);
  await act(() => vi.advanceTimersByTimeAsync(2_000));
  expect(list).toHaveBeenCalledTimes(2);

  act(() => result.current.update(decided));
  expect(result.current.requests).toEqual([decided]);
  await act(async () => oldRead.resolve([pending]));
  expect(result.current.requests).toEqual([decided]);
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
});
