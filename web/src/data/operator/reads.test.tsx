import { ApiError } from '@cma/client';
import { act, waitFor } from '@testing-library/react';
import type { PropsWithChildren } from 'react';
import { expect, it } from 'vitest';
import { operatorClient } from '../../operator/testFixtures';
import { renderHookWithQueryClient as renderHook } from '../../test/query';
import { useActivityActors, useEffectiveConfig, usePlatformSettings } from './reads';
import { QueryIdentity, type QueryAuthority } from '../queryIdentity';

it('distinguishes an older effective-config endpoint from refusal and allows an explicit retry', async () => {
  const client = operatorClient();
  const read = client.admin.readEffectiveConfig
    .mockRejectedValueOnce(new ApiError(404, 'Endpoint unavailable'))
    .mockRejectedValueOnce(new ApiError(503, 'Try again'))
    .mockRejectedValueOnce(new ApiError(403, 'Denied'));
  const { result } = renderHook(() => useEffectiveConfig(client, 'event-gateway'));
  expect(result.current).toMatchObject({ isPending: true, data: undefined });
  await waitFor(() => expect(result.current.data).toBeNull());
  expect(result.current.error).toBeNull();
  await act(async () => {
    await result.current.refetch();
  });
  await waitFor(() => expect(result.current.error).toMatchObject({ status: 503 }));
  expect(read).toHaveBeenCalledTimes(2);
  await act(async () => {
    await result.current.refetch();
  });
  await waitFor(() => expect(result.current.error).toMatchObject({ status: 403 }));
  expect(read.mock.calls.map(([service]) => service)).toEqual([
    'event-gateway',
    'event-gateway',
    'event-gateway',
  ]);
});

it('retains same-account editor settings through verification and clears them at the next epoch', async () => {
  const client = operatorClient();
  let authority: QueryAuthority = { epoch: 0, ready: true, canRead: () => authority.ready };
  const wrapper = ({ children }: PropsWithChildren) => (
    <QueryIdentity value={authority}>{children}</QueryIdentity>
  );
  const hook = renderHook(() => usePlatformSettings(client), { wrapper });
  await waitFor(() => expect(hook.result.current.editorBasis?.revision).toBeDefined());
  const existing = hook.result.current.editorBasis;
  authority = { ...authority, ready: false };
  hook.rerender();
  expect(hook.result.current.editorBasis).toBe(existing);
  expect(hook.result.current.data).toBeUndefined();
  authority = { ...authority, epoch: 1 };
  hook.rerender();
  expect(hook.result.current.editorBasis).toBeUndefined();
  expect(client.admin.readSettings).toHaveBeenCalledOnce();
});

it('aborts activity actor discovery and ignores a late search after unmount', async () => {
  const client = operatorClient();
  let finish!: (value: Awaited<ReturnType<typeof client.admin.searchActivityActors>>) => void;
  client.admin.searchActivityActors
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    )
    .mockResolvedValueOnce([]);
  const mount = () => renderHook(() => useActivityActors(client, 'sample', true));
  const former = mount();
  await waitFor(() => expect(client.admin.searchActivityActors).toHaveBeenCalledOnce());
  former.unmount();
  expect(client.admin.searchActivityActors.mock.calls[0]?.[1]?.signal?.aborted).toBe(true);
  await act(async () => finish([]));
  const current = mount();
  await waitFor(() => expect(current.result.current.data).toEqual([]));
  expect(client.admin.searchActivityActors.mock.calls.map(([search]) => search)).toEqual([
    'sample',
    'sample',
  ]);
});
