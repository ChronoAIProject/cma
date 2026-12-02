import { act, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { renderHookWithQueryClient } from '../../test/query';
import { useAgentFileCommand } from './commands';

it('surfaces an action error and permits a new command', async () => {
  const action = vi
    .fn()
    .mockRejectedValueOnce(new Error('Fixture failure'))
    .mockResolvedValueOnce(undefined);
  const command = { action, lifetime: new AbortController().signal, download: true };
  const hook = renderHookWithQueryClient(useAgentFileCommand);
  await act(async () => {
    await expect(hook.result.current.run(command)).rejects.toThrow('Fixture failure');
  });
  expect(action).toHaveBeenCalledTimes(1);
  await act(async () => {
    await expect(hook.result.current.run(command)).resolves.toBeUndefined();
  });
});

it('refuses a cancelled scope and aborts a late completion after unmount', async () => {
  let finish!: () => void;
  const action = vi.fn<(signal: AbortSignal) => Promise<void>>(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  const hook = renderHookWithQueryClient(useAgentFileCommand);
  await act(async () => {
    await expect(
      hook.result.current.run({ action, lifetime: AbortSignal.abort(), download: false }),
    ).rejects.toMatchObject({ name: 'AbortError' });
  });
  expect(action).not.toHaveBeenCalled();
  const pending = hook.result.current
    .run({ action, lifetime: new AbortController().signal, download: false })
    .catch((error: unknown) => error);
  await waitFor(() => expect(hook.result.current.isPending).toBe(true));
  const signal = action.mock.calls[0]?.[0];
  hook.unmount();
  expect(signal?.aborted).toBe(true);
  await act(async () => finish());
  expect(await pending).toMatchObject({ name: 'AbortError' });
});
