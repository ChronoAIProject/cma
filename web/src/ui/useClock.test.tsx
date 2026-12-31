import { act, fireEvent, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { useClock } from './useClock';

beforeEach(() => {
  vi.useFakeTimers({ now: 0 });
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});

const wait = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

it('renews the time each second while it is active', async () => {
  const clock = renderHook(({ active }) => useClock(active), { initialProps: { active: true } });
  await wait(2_000);
  expect(clock.result.current).toBe(2_000);
  clock.rerender({ active: false });
  await wait(2_000);
  expect(clock.result.current).toBe(2_000);
});

it('stands still on a hidden page and is right again when the window gets the focus', async () => {
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
  const clock = renderHook(() => useClock(true));
  await wait(2_500);
  expect(clock.result.current).toBe(0);
  hidden.mockReturnValue(false);
  fireEvent.focus(window);
  expect(clock.result.current).toBe(2_500);
});
