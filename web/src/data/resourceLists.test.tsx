import { createClient, ApiError } from '@cma/client';
import { act, renderHook, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { useSandboxList } from './resourceLists';

it('keeps an empty inventory distinct from a permanent denial and a pending scope', async () => {
  const sdk = createClient({ fetch: vi.fn() });
  const list = vi
    .spyOn(sdk.sandboxes, 'listAccessible')
    .mockRejectedValueOnce(new ApiError(503, 'Try again'))
    .mockResolvedValueOnce({ items: [] })
    .mockRejectedValueOnce(new ApiError(403, 'Denied'));
  const hook = renderHook(({ organization }) => useSandboxList(sdk, organization, true, 'next'), {
    initialProps: { organization: 'former' },
  });
  expect(hook.result.current.state).toEqual({ status: 'loading' });
  await waitFor(() =>
    expect(hook.result.current.state).toMatchObject({ status: 'error', httpStatus: 503 }),
  );
  act(() => hook.result.current.reload());
  await waitFor(() =>
    expect(hook.result.current.state).toEqual({ status: 'ready', value: { items: [] } }),
  );
  hook.rerender({ organization: 'current' });
  expect(hook.result.current.state).toEqual({ status: 'loading' });
  await waitFor(() =>
    expect(hook.result.current.state).toMatchObject({ status: 'error', httpStatus: 403 }),
  );
  expect(list.mock.calls.map(([options]) => [options?.organization, options?.cursor])).toEqual([
    ['former', 'next'],
    ['former', 'next'],
    ['current', 'next'],
  ]);
});
