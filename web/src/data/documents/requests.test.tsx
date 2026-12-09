import { act, renderHook, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { ApiError } from '@cma/client';
import { client } from '../../documents/DocumentPage.testFixture';
import { useDocumentCommand, useDocumentOperation, useDocumentRequest } from './requests';

it('cancels the previous viewer request and keeps its late finish out of the new request', () => {
  const api = client();
  const hook = renderHook(({ owner }) => useDocumentRequest(api, owner, 'document'), {
    initialProps: { owner: 'first' },
  });
  const first = hook.result.current.begin()!;
  expect(hook.result.current.pending()).toBe(true);
  expect(hook.result.current.begin()).toBeUndefined();
  hook.rerender({ owner: 'second' });
  expect(first.signal.aborted).toBe(true);
  const second = hook.result.current.begin()!;
  first.finish();
  expect(hook.result.current.pending()).toBe(true);
  expect(second.signal.aborted).toBe(false);
  hook.unmount();
  expect(second.signal.aborted).toBe(true);
});

it('keeps an explicit document command key through a transient failure and retry', async () => {
  const { result } = renderHook(() => useDocumentCommand<string>());
  const send = vi
    .fn()
    .mockRejectedValueOnce(new ApiError(503, 'Unavailable'))
    .mockResolvedValueOnce('saved');
  const signal = new AbortController().signal;
  await act(async () => {
    await expect(result.current(send, signal, 'original')).rejects.toMatchObject({ status: 503 });
    expect(send).toHaveBeenCalledTimes(1);
    await expect(result.current(send, signal, 'original')).resolves.toBe('saved');
  });
  expect(send.mock.calls.map(([options]) => options.idempotencyKey)).toEqual([
    'original',
    'original',
  ]);
});

it('keeps operation state pending until the supplied work finishes', async () => {
  const { result } = renderHook(useDocumentOperation);
  let finish!: () => void;
  const operation = vi.fn(
    () =>
      new Promise<void>((resolve) => {
        finish = resolve;
      }),
  );
  expect(result.current.isPending).toBe(false);
  act(() => result.current.mutate(operation));
  await waitFor(() => expect(result.current.isPending).toBe(true));
  await act(async () => finish());
  await waitFor(() => expect(result.current.isSuccess).toBe(true));
  expect(operation).toHaveBeenCalledOnce();
});
