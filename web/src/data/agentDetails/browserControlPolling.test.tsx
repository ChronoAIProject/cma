import { focusManager } from '@tanstack/react-query';
import { act } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { renderHookWithQueryClient } from '../../test/query';
import { useBrowserControlPolling } from './browserControlPolling';

afterEach(() => {
  focusManager.setFocused(undefined);
  vi.useRealTimers();
});

it('defers polling until visible, reconciles again after failure, and cancels replaced bindings', async () => {
  vi.useFakeTimers();
  focusManager.setFocused(false);
  let finish!: (value: undefined) => void;
  const reconcile = vi
    .fn<(signal: AbortSignal) => Promise<unknown>>()
    .mockRejectedValueOnce(new Error('Fixture outage'))
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    )
    .mockResolvedValue(undefined);
  const hook = renderHookWithQueryClient(
    ({ binding }) => useBrowserControlPolling('viewer', binding, true, reconcile),
    { initialProps: { binding: { id: 'first' } } },
  );
  await act(() => vi.advanceTimersByTimeAsync(3000));
  expect(reconcile).not.toHaveBeenCalled();

  act(() => focusManager.setFocused(true));
  await act(async () => {});
  expect(reconcile).toHaveBeenCalledTimes(1);
  await act(() => vi.advanceTimersByTimeAsync(1000));
  expect(reconcile).toHaveBeenCalledTimes(2);
  const old = reconcile.mock.calls[1]?.[0];
  hook.rerender({ binding: { id: 'second' } });
  expect(old?.aborted).toBe(true);
  await act(async () => finish(undefined));
  expect(reconcile).toHaveBeenCalledTimes(3);
  hook.unmount();
  await act(() => vi.advanceTimersByTimeAsync(3000));
  expect(reconcile).toHaveBeenCalledTimes(3);
});
