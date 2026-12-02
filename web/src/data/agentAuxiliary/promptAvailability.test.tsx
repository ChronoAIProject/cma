import { ApiError } from '@cma/client';
import { act, renderHook, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import type { CmaWebClient } from '../../api/client';
import { testClient } from '../../test/client';
import { useAgentPreferencesRead, usePromptAvailability } from './promptAvailability';

type Reader = NonNullable<CmaWebClient['readAgentPreferences']>;
const preferences = {
  title: 'Fixture',
  system_prompt: '',
  prompt_pending: false,
  prompt_supported: true,
  revision: 1,
};

it('loads support, clears it across viewers, and reports denial without another read', async () => {
  const read = vi
    .fn<Reader>()
    .mockResolvedValueOnce({ ...preferences, prompt_supported: false })
    .mockRejectedValueOnce(new ApiError(403, 'Preferences denied'))
    .mockResolvedValueOnce(preferences);
  const client = testClient({ readAgentPreferences: read });
  const hook = renderHook(
    ({ viewer, enabled }) => usePromptAvailability(client, 'agent', viewer, enabled),
    {
      initialProps: { viewer: 'former', enabled: true },
    },
  );
  expect(hook.result.current).toMatch(/checking/i);
  await waitFor(() => expect(hook.result.current).toMatch(/does not support/i));
  hook.rerender({ viewer: 'current', enabled: true });
  expect(hook.result.current).toMatch(/checking/i);
  await waitFor(() => expect(hook.result.current).toMatch(/could not check/i));
  expect(read).toHaveBeenCalledTimes(2);
  hook.rerender({ viewer: 'current', enabled: false });
  hook.rerender({ viewer: 'current', enabled: true });
  await waitFor(() => expect(hook.result.current).toBeUndefined());
  expect(read.mock.calls.map(([id]) => id)).toEqual(['agent', 'agent', 'agent']);
});

it('cancels a preference read after unmount and never returns the late result', async () => {
  let finish!: (value: typeof preferences) => void;
  const load = vi.fn<Reader>().mockImplementation(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  const client = testClient({ readAgentPreferences: load });
  const hook = renderHook(() => useAgentPreferencesRead(client, 'agent', 'viewer'));
  const result = hook.result.current(new AbortController().signal);
  const rejected = expect(result).rejects.toBeDefined();
  await waitFor(() => expect(load).toHaveBeenCalledOnce());
  hook.unmount();
  expect(load.mock.calls[0]?.[1]?.signal?.aborted).toBe(true);
  await act(async () => finish(preferences));
  await rejected;
});
