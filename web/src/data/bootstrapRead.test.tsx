import { isCancelledError } from '@tanstack/react-query';
import { act, renderHook } from '@testing-library/react';
import type { ReactNode } from 'react';
import { expect, it, vi } from 'vitest';
import { useBootstrapRead } from './bootstrapRead';
import { QueryAuthorityEpoch, QueryIdentityReady } from './queryIdentity';
import { deferred } from './testing/deferred.test-support';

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

it('keeps bootstrap reads independent during an authority refresh', async () => {
  let epoch = 1;
  const first = deferred<string>();
  const second = deferred<string>();
  const firstRead = vi.fn<(_signal: AbortSignal) => Promise<string>>(() => first.promise);
  const secondRead = vi.fn<(_signal: AbortSignal) => Promise<string>>(() => second.promise);
  function Wrapper({ children }: { children: ReactNode }) {
    return (
      <QueryAuthorityEpoch value={epoch}>
        <QueryIdentityReady value={false}>{children}</QueryIdentityReady>
      </QueryAuthorityEpoch>
    );
  }
  const hook = renderHook(useBootstrapRead, { wrapper: Wrapper });
  const discarded = hook.result.current(firstRead);
  const retained = hook.result.current(secondRead);
  const rejected = expect(discarded.result).rejects.toSatisfy(isCancelledError);

  epoch += 1;
  hook.rerender();
  expect(firstRead.mock.calls[0]?.[0].aborted).toBe(false);
  expect(secondRead.mock.calls[0]?.[0].aborted).toBe(false);

  discarded.cancel();
  expect(firstRead.mock.calls[0]?.[0].aborted).toBe(true);
  expect(secondRead.mock.calls[0]?.[0].aborted).toBe(false);

  await act(async () => {
    first.resolve('late fixture');
    second.resolve('bootstrap fixture');
  });
  await rejected;
  await expect(retained.result).resolves.toBe('bootstrap fixture');
});
