import { ApiError, type AgentEnvironment } from '@cma/client';
import { act, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import type { AgentFilesClient } from '../api/agentFiles';
import { renderHookWithQueryClient } from '../test/query';
import { useAgentEnvironment } from './agentEnvironment';

const available = { state: 'available', reason: 'observed', writable: true } as const;
const observation: AgentEnvironment = {
  agent_id: 'agent-a',
  runtime_incarnation: 'fixture-runtime',
  policy_revision: 1,
  revalidate_at: null,
  access_revalidate_at: null,
  browser: { ...available, scope: 'agent_browser' },
  control: { ...available, scope: 'agent_browser' },
  files: { ...available, scope: 'agent_browser' },
  replay: { ...available, scope: 'agent_browser' },
  operation_output: { ...available, scope: 'agent_browser' },
};

it('treats a missing environment as empty and clears denied or superseded observations', async () => {
  let respond!: (value: AgentEnvironment) => void;
  const pending = new Promise<AgentEnvironment>((resolve) => {
    respond = resolve;
  });
  const environment = vi
    .fn<NonNullable<AgentFilesClient['environment']>>()
    .mockRejectedValueOnce(new ApiError(404, 'Fixture missing'))
    .mockResolvedValueOnce(observation)
    .mockRejectedValueOnce(new ApiError(403, 'Fixture forbidden'))
    .mockReturnValueOnce(pending);
  const files = { environment } as unknown as AgentFilesClient;
  const hook = renderHookWithQueryClient(
    ({ subject }) => useAgentEnvironment(files, 'agent-a', true, subject),
    { initialProps: { subject: 'first' } },
  );
  expect(hook.result.current.state.status).toBe('loading');
  await act(async () => {});
  expect(hook.result.current.state).toEqual({ status: 'ready', value: undefined });
  await act(async () => hook.result.current.reload());
  expect(hook.result.current.state).toMatchObject({
    status: 'ready',
    value: { agent_id: 'agent-a' },
  });
  await act(async () => hook.result.current.reload());
  expect(hook.result.current.state).toMatchObject({ status: 'error', httpStatus: 403 });
  hook.rerender({ subject: 'second' });
  expect(hook.result.current.state).toEqual({ status: 'loading' });
  await waitFor(() => expect(environment).toHaveBeenCalledTimes(4));
  const signal = environment.mock.calls[3]?.[1]?.signal;
  expect(signal?.aborted).toBe(false);
  hook.unmount();
  expect(signal?.aborted).toBe(true);
  await act(async () => respond(observation));
  expect(hook.result.current.state).toEqual({ status: 'loading' });
});
