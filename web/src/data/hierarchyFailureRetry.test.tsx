import { ApiError, ProtocolError, TimeoutError, TransportError } from '@cma/client';
import { focusManager, onlineManager } from '@tanstack/react-query';
import { act } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { AuthorizedValue } from './authorizedTypes';
import { renderHookWithQueryClient } from '../test/query';
import { deferred } from './testing/deferred.test-support';
import { useAuthorizedQuery } from './useAuthorizedQuery';

type Read = (signal: AbortSignal) => Promise<AuthorizedValue<string>>;

function mount(read: Read) {
  return renderHookWithQueryClient(
    ({ userId, authEpoch, enabled }) => [
      useHierarchy(read, userId, authEpoch, enabled),
      useHierarchy(read, userId, authEpoch, enabled),
    ],
    { initialProps: { userId: 'viewer', authEpoch: 1, enabled: true } },
  );
}

function useHierarchy(read: Read, userId: string, authEpoch: number, enabled: boolean) {
  return useAuthorizedQuery({
    identity: { userId, authEpoch },
    key: ['fixture-hierarchy'],
    read: enabled ? read : undefined,
    resourceClass: 'hierarchy',
  });
}

const tick = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
const settle = () => act(async () => {});

beforeEach(() => {
  vi.useFakeTimers();
  focusManager.setFocused(true);
  onlineManager.setOnline(true);
});

afterEach(() => {
  focusManager.setFocused(undefined);
  onlineManager.setOnline(true);
  vi.useRealTimers();
});

it.each([
  new ApiError(429, 'Limited'),
  new ApiError(500, 'Unavailable'),
  new ApiError(503, 'Unavailable'),
  new TransportError('Disconnected'),
  new TimeoutError(15_000),
  new TypeError('Network failure'),
])('recovers a temporary hierarchy failure %s with one shared read', async (failure) => {
  const read = vi
    .fn<Read>()
    .mockRejectedValueOnce(failure)
    .mockResolvedValue({ value: 'recovered' });
  const { result } = mount(read);
  await settle();
  expect(result.current[0]?.state.status).toBe('error');
  expect(read).toHaveBeenCalledOnce();
  await tick(29_999);
  expect(read).toHaveBeenCalledOnce();
  await tick(1);
  expect(read).toHaveBeenCalledTimes(2);
  for (const reader of result.current)
    expect(reader.state).toEqual({ status: 'ready', value: 'recovered' });
  await tick(150_000);
  expect(read).toHaveBeenCalledTimes(2);
});

it('keeps a 90-second hierarchy Retry-After floor and coalesces a held read', async () => {
  const jitter = vi.spyOn(Math, 'random').mockReturnValue(0);
  const pending = deferred<AuthorizedValue<string>>();
  const read = vi
    .fn<Read>()
    .mockRejectedValueOnce(new ApiError(503, 'Unavailable', undefined, undefined, 90_000))
    .mockImplementation(() => pending.promise);
  const { result } = mount(read);
  await settle();
  await tick(89_999);
  await act(async () => result.current[0]?.reload());
  expect(read).toHaveBeenCalledOnce();
  await tick(1);
  expect(read).toHaveBeenCalledTimes(2);
  await tick(10_000);
  expect(read).toHaveBeenCalledTimes(2);
  await act(async () => pending.resolve({ value: 'recovered' }));
  expect(read).toHaveBeenCalledTimes(2);
  expect(result.current[0]?.state).toEqual({ status: 'ready', value: 'recovered' });
  jitter.mockRestore();
});

it.each([401, 403, 404])(
  'keeps HTTP %s fenced through a temporary explicit recheck failure',
  async (status) => {
    const read = vi
      .fn<Read>()
      .mockRejectedValueOnce(new ApiError(status, 'Refused'))
      .mockRejectedValueOnce(new ApiError(503, 'Unavailable'))
      .mockResolvedValue({ value: 'verified' });
    const { result } = mount(read);
    const refused = { status: 'error', httpStatus: status };
    await settle();
    await act(async () => {
      result.current[0]?.refresh('event');
      result.current[1]?.refresh('mutation');
    });
    await tick(150_000);
    expect(read).toHaveBeenCalledOnce();
    await act(async () => result.current[0]?.reload());
    expect(read).toHaveBeenCalledTimes(2);
    for (const reader of result.current) expect(reader.state).toMatchObject(refused);
    await tick(150_000);
    expect(read).toHaveBeenCalledTimes(2);
    expect(result.current[0]?.state).toMatchObject(refused);
    await act(async () => result.current[0]?.reload());
    expect(result.current[0]?.state).toEqual({ status: 'ready', value: 'verified' });
  },
);

it.each([
  new ApiError(410, 'Gone'),
  new ApiError(408, 'Nonretryable'),
  new ProtocolError('Malformed hierarchy'),
  new Error('Hierarchy identity mismatch'),
])('keeps definitive hierarchy failure %s idle', async (failure) => {
  const read = vi.fn<Read>().mockRejectedValue(failure);
  const { result } = mount(read);
  await settle();
  await tick(150_000);
  expect(read).toHaveBeenCalledOnce();
  expect(result.current[0]?.state.status).toBe('error');
});

it.each(['hidden', 'offline', 'disabled', 'unmounted'] as const)(
  'does not dispatch a scheduled hierarchy retry while %s',
  async (mode) => {
    const read = vi.fn<Read>().mockRejectedValue(new TransportError('Unavailable'));
    const hook = mount(read);
    await settle();
    if (mode === 'hidden') act(() => focusManager.setFocused(false));
    if (mode === 'offline') act(() => onlineManager.setOnline(false));
    if (mode === 'disabled') hook.rerender({ userId: 'viewer', authEpoch: 1, enabled: false });
    if (mode === 'unmounted') hook.unmount();
    await tick(90_000);
    expect(read).toHaveBeenCalledOnce();
    if (mode !== 'unmounted') hook.unmount();
  },
);

it.each([
  { userId: 'other-viewer', authEpoch: 1 },
  { userId: 'viewer', authEpoch: 2 },
])('cancels a held retry when authority changes to %j', async (authority) => {
  const late = deferred<AuthorizedValue<string>>();
  const read = vi
    .fn<Read>()
    .mockRejectedValueOnce(new ApiError(503, 'Unavailable'))
    .mockImplementationOnce(() => late.promise)
    .mockResolvedValue({ value: 'replacement' });
  const hook = mount(read);
  await settle();
  await tick(30_000);
  expect(read).toHaveBeenCalledTimes(2);
  const signal = read.mock.calls[1]![0];
  hook.rerender({ ...authority, enabled: true });
  await settle();
  expect(signal.aborted).toBe(true);
  await act(async () => late.resolve({ value: 'previous authority' }));
  expect(read).toHaveBeenCalledTimes(3);
  expect(hook.result.current[0]?.state).toEqual({ status: 'ready', value: 'replacement' });
});
