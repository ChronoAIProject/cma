import { createClient, type EffectiveAccess } from '@cma/client';
import { act, renderHook, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { useAccessSummaries } from './useAccessSummaries';

it('keeps an empty batch idle, then aborts all outstanding policy reads when the view unmounts', async () => {
  const sdk = createClient({ fetch: vi.fn() });
  const finish: ((value: EffectiveAccess) => void)[] = [];
  const read = vi
    .spyOn(sdk.resourceAccess, 'effective')
    .mockImplementation(() => new Promise((resolve) => finish.push(resolve)));
  const ids = ['agent-a', 'agent-b', 'agent-c', 'agent-d', 'agent-e'];
  const hook = renderHook(({ selected }) => useAccessSummaries(sdk, 'agent', selected), {
    initialProps: { selected: [] as string[] },
  });
  expect(hook.result.current.status).toBe('ready');
  expect(read).not.toHaveBeenCalled();
  hook.rerender({ selected: ids });
  expect(hook.result.current.get('agent-a')).toEqual({ status: 'pending' });
  await waitFor(() => expect(read).toHaveBeenCalledTimes(4));
  hook.unmount();
  expect(read.mock.calls.every(([, , options]) => options?.signal?.aborted)).toBe(true);
  await act(async () =>
    finish.forEach((resolve) =>
      resolve({
        capabilities: ['view_details'],
        revalidate_at: null,
        policy_revision: 1,
      }),
    ),
  );
  expect(read.mock.calls.map(([, id]) => id)).toEqual(ids.slice(0, 4));
});
