import { ApiError } from '@cma/client';
import { act, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import type { AgentModelOption, CmaWebClient } from '../../api/client';
import { renderHookWithQueryClient } from '../../test/query';
import { useAgentModels } from './models';

const models = [{ id: 'fixture-model', label: 'Fixture model', available: true }];

it('loads an empty catalog, then publishes a refreshed catalog', async () => {
  let finish!: (value: readonly AgentModelOption[]) => void;
  const readAgentModels = vi
    .fn<NonNullable<CmaWebClient['readAgentModels']>>()
    .mockResolvedValueOnce([])
    .mockImplementation(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    );
  const client = { readAgentModels };
  const hook = renderHookWithQueryClient(() =>
    useAgentModels(client, 'agent', 'owner', true, false),
  );

  expect(hook.result.current).toMatchObject({ models: [], loading: true });
  await waitFor(() => expect(hook.result.current.loading).toBe(false));
  expect(hook.result.current.models).toEqual([]);
  act(() => hook.result.current.retry());
  await waitFor(() => expect(hook.result.current.loading).toBe(true));
  await act(async () => finish(models));
  await waitFor(() => expect(hook.result.current).toMatchObject({ models, loading: false }));
});

it.each([403, 503])(
  'surfaces HTTP %i without retaining the old catalog and retries on request',
  async (status) => {
    const readAgentModels = vi
      .fn<NonNullable<CmaWebClient['readAgentModels']>>()
      .mockResolvedValueOnce(models)
      .mockRejectedValueOnce(new ApiError(status, 'Fixture rejection'))
      .mockResolvedValueOnce([]);
    const client = { readAgentModels };
    const hook = renderHookWithQueryClient(() =>
      useAgentModels(client, 'agent', 'owner', true, false),
    );

    await waitFor(() => expect(hook.result.current.models).toEqual(models));
    act(() => hook.result.current.retry());
    await waitFor(() => expect(hook.result.current.error).toBe('Fixture rejection'));
    expect(hook.result.current.models).toEqual([]);
    expect(readAgentModels).toHaveBeenCalledTimes(2);
    act(() => hook.result.current.retry());
    await waitFor(() =>
      expect(hook.result.current).toMatchObject({ models: [], loading: false, error: undefined }),
    );
    expect(readAgentModels).toHaveBeenCalledTimes(3);
  },
);

it('clears the catalog on an account change and ignores late replies after unmount', async () => {
  let respond!: (value: readonly AgentModelOption[]) => void;
  const pending = new Promise<readonly AgentModelOption[]>((resolve) => {
    respond = resolve;
  });
  const readAgentModels = vi
    .fn<NonNullable<CmaWebClient['readAgentModels']>>(() => pending)
    .mockResolvedValueOnce(models);
  const client = { readAgentModels };
  const hook = renderHookWithQueryClient(
    ({ viewer }) => useAgentModels(client, 'agent', viewer, true, false),
    { initialProps: { viewer: 'owner-a' } },
  );
  await waitFor(() => expect(hook.result.current.models).toEqual(models));
  hook.rerender({ viewer: 'owner-b' });
  expect(hook.result.current).toMatchObject({ models: [], loading: true });
  await waitFor(() => expect(readAgentModels).toHaveBeenCalledTimes(2));
  const signal = readAgentModels.mock.calls[1]?.[1]?.signal;
  const last = hook.result.current;
  hook.unmount();
  expect(signal?.aborted).toBe(true);
  await act(async () => respond(models));
  expect(hook.result.current).toBe(last);
});

it('retains confirmed model labels during a busy transition until its catalogue settles', async () => {
  let finish!: (value: readonly AgentModelOption[]) => void;
  const readAgentModels = vi
    .fn<NonNullable<CmaWebClient['readAgentModels']>>()
    .mockResolvedValueOnce(models)
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    );
  const client = { readAgentModels };
  const hook = renderHookWithQueryClient(
    ({ applying }) => useAgentModels(client, 'agent', 'owner', true, applying),
    { initialProps: { applying: true } },
  );
  await waitFor(() => expect(hook.result.current.models).toEqual(models));
  hook.rerender({ applying: false });
  expect(hook.result.current).toMatchObject({ models, loading: true });
  await waitFor(() => expect(readAgentModels).toHaveBeenCalledTimes(2));
  await act(async () => finish([]));
  await waitFor(() => expect(hook.result.current).toMatchObject({ models: [], loading: false }));
});
