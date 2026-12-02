import { renderHook, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { useAgentDetailRequest } from './request';

it('returns the original result for an active Agent and viewer', async () => {
  const { result } = renderHook(() => useAgentDetailRequest('agent-one', 'viewer-one'));
  const read = vi.fn(async () => ({ value: 'loaded' }));

  await expect(result.current('settings', undefined, read)).resolves.toEqual({ value: 'loaded' });
  expect(read).toHaveBeenCalledExactlyOnceWith(expect.any(AbortSignal));
});

it('preserves real request failures for the active viewer', async () => {
  const { result } = renderHook(() => useAgentDetailRequest('agent-one', 'viewer-one'));
  const unavailable = new Error('Agent unavailable');
  const read = vi.fn().mockRejectedValue(unavailable);

  await expect(result.current('settings', undefined, read)).rejects.toBe(unavailable);
});

it('cancels in-flight reads and refuses callbacks retained by the old viewer', async () => {
  const { result, rerender } = renderHook(
    ({ viewer }) => useAgentDetailRequest('agent-one', viewer),
    { initialProps: { viewer: 'viewer-one' } },
  );
  let release!: (signal: AbortSignal) => void;
  const started = new Promise<AbortSignal>((resolve) => {
    release = resolve;
  });
  const read = vi.fn((signal: AbortSignal) => {
    release(signal);
    return new Promise<string>(() => {});
  });
  const previous = result.current;
  const pending = previous('settings', undefined, read);
  const outcome = expect(pending).rejects.toMatchObject({ name: 'AbortError' });
  const signal = await started;

  rerender({ viewer: 'viewer-two' });

  expect(signal.aborted).toBe(true);
  await outcome;
  await expect(previous('settings', undefined, read)).rejects.toMatchObject({ name: 'AbortError' });
  expect(read).toHaveBeenCalledTimes(1);
  await expect(result.current('settings', undefined, async () => 'current')).resolves.toBe(
    'current',
  );
});

it('returns an empty read only on explicit retry after a transient error', async () => {
  const { result } = renderHook(() => useAgentDetailRequest('agent-one', 'viewer-one'));
  const read = vi
    .fn()
    .mockRejectedValueOnce(new Error('Fixture response lost'))
    .mockResolvedValueOnce([]);
  await expect(result.current('settings', undefined, read)).rejects.toThrow(
    'Fixture response lost',
  );
  expect(read).toHaveBeenCalledTimes(1);
  await expect(result.current('settings', undefined, read)).resolves.toEqual([]);
  expect(read).toHaveBeenCalledTimes(2);
});

it('aborts a late explicit read after unmount', async () => {
  const hook = renderHook(() => useAgentDetailRequest('agent-one', 'viewer-one'));
  let finish!: (value: string) => void;
  const read = vi.fn<(signal: AbortSignal) => Promise<string>>(
    () =>
      new Promise<string>((resolve) => {
        finish = resolve;
      }),
  );
  const pending = hook.result.current('settings', undefined, read);
  const rejected = expect(pending).rejects.toMatchObject({ name: 'AbortError' });
  await waitFor(() => expect(read).toHaveBeenCalledOnce());
  hook.unmount();
  expect(read.mock.calls[0]?.[0].aborted).toBe(true);
  finish('obsolete');
  await rejected;
});
