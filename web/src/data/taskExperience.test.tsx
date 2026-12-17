import { act, fireEvent, renderHook, waitFor } from '@testing-library/react';
import { ApiError } from '@cma/client';
import { expect, it, vi } from 'vitest';
import type { CmaWebClient } from '../api/client';
import { testClient } from '../test/client';
import { useTaskExperience } from './taskExperience';

type Read = NonNullable<CmaWebClient['taskExperience']>['read'];
type Policy = Awaited<ReturnType<Read>>;
function policy(account: string): Policy {
  return {
    object: 'cma.ui.task_experience',
    schema_version: 1,
    account_id: account,
    capabilities: {
      task_home_admission: true,
      suggested_followup_admission: false,
      desktop_enable: false,
      browser_takeover: false,
      replay_presentation: false,
    },
  };
}

it('recovers a transient policy read on focus and clears admission after permanent denial', async () => {
  const read = vi
    .fn<Read>()
    .mockRejectedValueOnce(new ApiError(503, 'Unavailable'))
    .mockResolvedValueOnce(policy('owner'))
    .mockRejectedValueOnce(new ApiError(403, 'Denied'));
  const client = testClient({ taskExperience: { read } });
  const { result, rerender } = renderHook(() => useTaskExperience(client, 'owner'));
  expect(result.current).toMatchObject({ settled: false, task_home_admission: false });
  const pending = result.current;
  rerender();
  expect(result.current).toBe(pending);
  await waitFor(() => expect(result.current.settled).toBe(true));
  expect(read).toHaveBeenCalledOnce();
  fireEvent(window, new Event('focus'));
  await waitFor(() => expect(result.current.task_home_admission).toBe(true));
  const admitted = result.current;
  rerender();
  expect(result.current).toBe(admitted);
  fireEvent(window, new Event('focus'));
  await waitFor(() =>
    expect(result.current).toMatchObject({
      settled: true,
      confirmed: false,
      task_home_admission: false,
    }),
  );
  expect(read).toHaveBeenCalledTimes(3);
});

it('aborts the first account read on unmount and does not apply its late capability', async () => {
  let finish!: (value: Policy) => void;
  const read = vi
    .fn<Read>()
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    )
    .mockResolvedValueOnce(policy('former'));
  const client = testClient({ taskExperience: { read } });
  const previous = renderHook(() => useTaskExperience(client, 'former'));
  await waitFor(() => expect(read).toHaveBeenCalledOnce());
  previous.unmount();
  expect(read.mock.calls[0]?.[0]?.signal?.aborted).toBe(true);
  await act(async () => finish(policy('former')));
  const current = renderHook(() => useTaskExperience(client, 'current'));
  await waitFor(() => expect(current.result.current.settled).toBe(true));
  expect(current.result.current).toMatchObject({ confirmed: false, task_home_admission: false });
  expect(read).toHaveBeenCalledTimes(2);
});
