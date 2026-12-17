import { performance as wallClock } from 'node:perf_hooks';
import { act, cleanup, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { ApiError } from '@cma/client';
import { connectionClient, ConnectionFailure } from './client';
import { useConnectionRetry } from './connectionRetry';
import type { WizardProps } from './ConnectionWizard.types';

const wallNow = wallClock.now.bind(wallClock);
const maximum = 2_147_483_647;
const props: WizardProps = {
  target: { type: 'agent', id: 'synthetic-agent' },
  onReady: () => {},
};
let startedAt = 0;
beforeEach(() => {
  startedAt = wallNow();
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date', 'performance'] });
});
afterEach(() => {
  try {
    cleanup();
    vi.clearAllTimers();
  } finally {
    vi.useRealTimers();
    vi.restoreAllMocks();
  }
  expect(wallNow() - startedAt).toBeLessThan(4999);
});

it.each([429, 502, 503, 504])('honors a bounded typed HTTP %s floor', (status) => {
  const { result } = renderHook(() => useConnectionRetry(props));
  act(() =>
    result.current.record(new ApiError(status, 'Synthetic outage', undefined, undefined, maximum)),
  );
  expect(result.current.remaining()).toBe(maximum);
  expect(result.current.delay(10000)).toBe(maximum);
  act(() => vi.advanceTimersByTime(maximum - 1));
  expect(result.current.remaining()).toBe(1);
  act(() => vi.advanceTimersByTime(1));
  expect(result.current.remaining()).toBe(0);
  expect(result.current.delay(1)).toBe(4000);
});

it.each([undefined, NaN, Infinity, -1, 0, 0.5, maximum + 1, Number.MAX_SAFE_INTEGER])(
  'ignores invalid numeric metadata %s',
  (delay) => {
    const { result } = renderHook(() => useConnectionRetry(props));
    act(() => result.current.record(new ConnectionFailure(503, 'identity_unavailable', delay)));
    expect(result.current.remaining()).toBe(0);
    expect([0, 1, 2, 3, 4].map(result.current.delay)).toEqual([2000, 4000, 8000, 15000, 15000]);
  },
);

it.each([
  new ApiError(401, 'Synthetic refusal', undefined, undefined, 90_000),
  new ApiError(403, 'Synthetic refusal', undefined, undefined, 90_000),
  new ApiError(500, 'Synthetic failure', undefined, undefined, 90_000),
  { status: 503, retryAfterMs: 90_000 },
  Object.assign(new Error('Synthetic untyped failure'), { status: 503, retryAfterMs: 90_000 }),
  Object.assign(new ApiError(503, 'Synthetic invalid metadata'), { retryAfterMs: '90000' }),
])('ignores unsupported or untyped metadata %j', (cause) => {
  const { result } = renderHook(() => useConnectionRetry(props));
  act(() => result.current.record(cause));
  expect(result.current.remaining()).toBe(0);
  expect(result.current.delay(1)).toBe(4000);
});

it('rounds the remaining floor upward and never lowers an overlapping deadline', () => {
  const { result } = renderHook(() => useConnectionRetry(props));
  act(() => result.current.record(new ConnectionFailure(503, 'identity_unavailable', 90_000)));
  const clock = vi.spyOn(performance, 'now').mockReturnValue(0.5);
  expect(result.current.remaining()).toBe(90_000);
  clock.mockRestore();
  act(() => vi.advanceTimersByTime(4000));
  act(() => result.current.record(new ConnectionFailure(503, 'identity_unavailable', 1000)));
  expect(result.current.remaining()).toBe(86_000);
  vi.setSystemTime(new Date('2036-12-04T00:00:00Z'));
  expect(result.current.remaining()).toBe(86_000);
  act(() => result.current.record(new ConnectionFailure(503, 'identity_unavailable', 90_000)));
  expect(result.current.remaining()).toBe(90_000);
});

it.each([
  { target: { type: 'agent' as const, id: 'synthetic-next-agent' } },
  { expectedOwner: 'synthetic-next-owner' },
  { forceSubscription: true },
  { client: { ...connectionClient } },
])('keeps equal-scope rerenders stable and resets changed scope %j', (change) => {
  const { result, rerender } = renderHook(useConnectionRetry, { initialProps: props });
  const initial = result.current;
  act(() => initial.record(new ConnectionFailure(503, 'identity_unavailable', 90_000)));
  rerender({ ...props, target: { ...props.target } });
  expect(result.current).toBe(initial);
  expect(result.current.remaining()).toBe(90_000);
  rerender({ ...props, ...change });
  expect(result.current).not.toBe(initial);
  expect(result.current.remaining()).toBe(0);
});
