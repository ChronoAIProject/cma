import { ApiError, type AgentEnvironment } from '@cma/client';
import { act, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import type { AgentFilesClient } from '../../api/agentFiles';
import { renderHookWithQueryClient as renderHook } from '../../test/query';
import { useReviewConfirmation } from './reviewConfirmation';

const unavailable = {
  state: 'unsupported',
  reason: 'unsupported',
  scope: 'agent_browser',
  writable: false,
} as const;
const observation: AgentEnvironment = {
  agent_id: 'agent',
  runtime_incarnation: 'fixture',
  policy_revision: 1,
  revalidate_at: null,
  access_revalidate_at: null,
  browser: unavailable,
  control: unavailable,
  files: unavailable,
  replay: unavailable,
  operation_output: unavailable,
};

function fixture() {
  const environment = vi.fn<NonNullable<AgentFilesClient['environment']>>();
  const files: AgentFilesClient = {
    environment,
    list: vi.fn(),
    read: vi.fn(),
    download: vi.fn(),
    write: vi.fn(),
    remove: vi.fn(),
  };
  const hook = renderHook(
    ({ binding, allowed }) => useReviewConfirmation('agent', binding, files, allowed),
    {
      initialProps: { binding: 'original', allowed: true },
    },
  );
  return { ...hook, environment, accept: vi.fn(), fail: vi.fn() };
}

it('checks once per explicit confirmation and allows retry after a refusal', async () => {
  const hook = fixture();
  hook.environment
    .mockRejectedValueOnce(new ApiError(403, 'Denied'))
    .mockResolvedValueOnce(observation);
  expect(hook.environment).not.toHaveBeenCalled();
  await act(async () => hook.result.current.run(hook.accept, hook.fail));
  expect(hook.fail).toHaveBeenCalledOnce();
  expect(hook.accept).not.toHaveBeenCalled();
  expect(hook.environment).toHaveBeenCalledOnce();
  await act(async () => hook.result.current.run(hook.accept, hook.fail));
  expect(hook.accept).toHaveBeenCalledExactlyOnceWith(observation, expect.any(AbortSignal));
  expect(hook.environment).toHaveBeenLastCalledWith(
    'agent',
    { signal: expect.any(AbortSignal) },
    true,
  );
});

it('aborts a pending confirmation when the binding changes and ignores its late success', async () => {
  const hook = fixture();
  let finish!: (value: AgentEnvironment) => void;
  hook.environment.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  act(() => {
    void hook.result.current.run(hook.accept, hook.fail);
  });
  await waitFor(() => expect(hook.result.current.preparing).toBe(true));
  hook.rerender({ binding: 'changed', allowed: false });
  expect(hook.environment.mock.calls[0]?.[1]?.signal?.aborted).toBe(true);
  await act(async () => finish(observation));
  expect(hook.accept).not.toHaveBeenCalled();
  expect(hook.fail).not.toHaveBeenCalled();
  await act(async () => hook.result.current.run(hook.accept, hook.fail));
  expect(hook.environment).toHaveBeenCalledOnce();
});
