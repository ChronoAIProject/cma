import { isCancelledError } from '@tanstack/react-query';
import { act, renderHook } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { useBootstrapRead } from './bootstrapRead';

it('runs explicit reads independently and returns an empty result as a success', async () => {
  const hook = renderHook(useBootstrapRead);
  const read = vi.fn(async () => []);
  expect(read).not.toHaveBeenCalled();

  const first = hook.result.current(read);
  const second = hook.result.current(async () => ['fixture']);
  expect(first.cancelled).toBe(false);
  await expect(second.result).resolves.toEqual(['fixture']);
  await expect(first.result).resolves.toEqual([]);
  expect(read).toHaveBeenCalledTimes(1);
});

it.each([403, 503])('preserves HTTP %i and allows a later explicit read', async (status) => {
  const hook = renderHook(useBootstrapRead);
  const error = Object.assign(new Error('Fixture refusal'), { status });
  const read = vi.fn(async () => ['recovered']).mockRejectedValueOnce(error);

  await expect(hook.result.current(read).result).rejects.toBe(error);
  expect(read).toHaveBeenCalledTimes(1);
  await expect(hook.result.current(read).result).resolves.toEqual(['recovered']);
});

it('cancels the caller-owned read and discards a late response after unmount', async () => {
  const hook = renderHook(useBootstrapRead);
  let respond!: (value: string) => void;
  const pending = new Promise<string>((resolve) => {
    respond = resolve;
  });
  const read = vi.fn<(signal: AbortSignal) => Promise<string>>(() => pending);
  const request = hook.result.current(read);
  const rejected = expect(request.result).rejects.toSatisfy(isCancelledError);

  request.cancel();
  hook.unmount();
  expect(request.cancelled).toBe(true);
  expect(read.mock.calls[0]?.[0].aborted).toBe(true);
  await act(async () => respond('late fixture'));
  await rejected;
});
