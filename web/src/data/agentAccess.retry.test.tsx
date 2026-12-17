import { ApiError, createClient, type EffectiveAccess } from '@cma/client';
import { hashKey, QueryClientProvider } from '@tanstack/react-query';
import { act, renderHook, waitFor } from '@testing-library/react';
import type { PropsWithChildren } from 'react';
import { expect, it, vi } from 'vitest';
import { WIRE_AGENT } from '../test/rest';
import { useAgentAccess } from './agentAccess';
import { rememberRetryFloor } from './authorizedRetry';
import { createQueryClient } from './queryClient';
import { useEffectiveResourceAccess } from './resourceAccess';
import { agentPointRetryKey } from './resourceRecheck';
import { resourceRefusals } from './resourceRefusal';
import { resourceScopeId } from './sourceIdentity';
import { deferred } from './testing/deferred.test-support';

const agentId = WIRE_AGENT.id;
const point = ['agent', agentId] as const;
const proof: EffectiveAccess = {
  capabilities: ['view_details'],
  owner: { kind: 'person', is_current_person: true },
  revalidate_at: null,
  policy_revision: 1,
};

async function withdrawnAgent() {
  const cache = createQueryClient();
  const client = createClient({ fetch: async () => Response.json(WIRE_AGENT) });
  const detail = await client.agents.readAccessible(agentId);
  const readDetail = vi.spyOn(client.agents, 'readAccessible').mockResolvedValue(detail);
  const readProof = vi.spyOn(client.resourceAccess, 'effective').mockResolvedValue(proof);
  const scope = resourceRefusals(cache, 'standalone', 0, resourceScopeId(client));
  const view = renderHook(
    (visible: boolean) => {
      const access = useEffectiveResourceAccess(client, 'agent', agentId, visible);
      return useAgentAccess(client, agentId, undefined, undefined, access, visible);
    },
    {
      initialProps: true,
      wrapper: ({ children }: PropsWithChildren) => (
        <QueryClientProvider client={cache}>{children}</QueryClientProvider>
      ),
    },
  );
  await waitFor(() => expect(view.result.current.state).toMatchObject({ status: 'ready' }));
  readDetail.mockRejectedValueOnce(new ApiError(404, 'Withdrawn Agent'));
  act(() => view.result.current.retry());
  await waitFor(() => {
    expect(view.result.current.state).toMatchObject({ status: 'error', httpStatus: 404 });
    expect(view.result.current.retrying).toBe(false);
  });
  const refusal = scope.current(point);
  expect(refusal?.withdrawn).toBe(true);
  readDetail.mockClear();
  readProof.mockClear();
  return { view, scope, refusal, readDetail, readProof, detail, cache, client };
}

it.each(['detail first', 'access first'] as const)(
  'waits for both fresh proofs before restoring an explicitly retried Agent (%s)',
  async (order) => {
    const { view, scope, refusal, readDetail, readProof, detail } = await withdrawnAgent();
    const heldDetail = deferred<typeof detail>();
    const heldProof = deferred<EffectiveAccess>();
    readDetail.mockReturnValueOnce(heldDetail.promise);
    readProof.mockReturnValueOnce(heldProof.promise);
    act(() => view.result.current.retry());
    await waitFor(() => {
      expect(readDetail).toHaveBeenCalledOnce();
      expect(readProof).toHaveBeenCalledOnce();
    });
    const releaseDetail = () => act(async () => heldDetail.resolve(detail));
    const releaseProof = () => act(async () => heldProof.resolve(proof));
    await (order === 'detail first' ? releaseDetail() : releaseProof());
    expect(scope.current(point)).toBe(refusal);
    expect(view.result.current.personalReady).toBe(false);
    await (order === 'detail first' ? releaseProof() : releaseDetail());
    await waitFor(() => {
      expect(view.result.current.state.status).toBe('ready');
      expect(view.result.current.personalLineage?.workspaceId).toBe(WIRE_AGENT.workspace.id);
    });
    expect(scope.current(point)?.withdrawn).toBe(false);
    expect(readDetail).toHaveBeenCalledOnce();
    expect(readProof).toHaveBeenCalledOnce();
  },
);

it('cancels both pending proofs when the initiating Agent view hides', async () => {
  const { view, scope, refusal, readDetail, readProof, detail } = await withdrawnAgent();
  const heldDetail = deferred<typeof detail>();
  const heldProof = deferred<EffectiveAccess>();
  readDetail.mockReturnValueOnce(heldDetail.promise);
  readProof.mockReturnValueOnce(heldProof.promise);
  act(() => view.result.current.retry());
  await waitFor(() => {
    expect(readDetail).toHaveBeenCalledOnce();
    expect(readProof).toHaveBeenCalledOnce();
  });
  view.rerender(false);
  await act(async () => {
    heldDetail.resolve(detail);
    heldProof.resolve(proof);
  });
  expect(scope.current(point)).toBe(refusal);
  expect(view.result.current.personalReady).toBe(false);
});

it.each([false, true])(
  'keeps both proof reads behind either retry floor (access: %s)',
  async (effective) => {
    const { view, scope, refusal, readDetail, readProof, cache, client } = await withdrawnAgent();
    const clock = vi.spyOn(Date, 'now');
    const now = clock();
    rememberRetryFloor(
      cache,
      hashKey([
        'standalone',
        0,
        ...agentPointRetryKey(resourceScopeId(client), agentId, effective),
      ]),
      {
        retryAt: now + 90_000,
        failures: 1,
        httpStatus: 503,
        transient: true,
      },
    );
    try {
      await act(async () => view.result.current.retry());
      expect(readDetail).not.toHaveBeenCalled();
      expect(readProof).not.toHaveBeenCalled();
      expect(scope.current(point)).toBe(refusal);
      clock.mockReturnValue(now + 90_001);
      await act(async () => {});
      expect(readDetail).not.toHaveBeenCalled();
      expect(readProof).not.toHaveBeenCalled();
      act(() => view.result.current.retry());
      await waitFor(() => expect(view.result.current.state.status).toBe('ready'));
      expect(readDetail).toHaveBeenCalledOnce();
      expect(readProof).toHaveBeenCalledOnce();
    } finally {
      clock.mockRestore();
    }
  },
);

it.each([
  'new refusal',
  'wrong Agent',
  'wrong owner',
  'expired proof',
  'detail 503',
  'access 503',
] as const)('keeps the Agent withdrawn when a paired Retry encounters %s', async (failure) => {
  const { view, scope, refusal, readDetail, readProof, detail } = await withdrawnAgent();
  const heldDetail = deferred<typeof detail>();
  const heldProof = deferred<EffectiveAccess>();
  readDetail.mockReturnValueOnce(heldDetail.promise);
  readProof.mockReturnValueOnce(heldProof.promise);
  act(() => view.result.current.retry());
  await waitFor(() => {
    expect(readDetail).toHaveBeenCalledOnce();
    expect(readProof).toHaveBeenCalledOnce();
  });
  let expected = refusal;
  await act(async () => {
    if (failure === 'new refusal') {
      scope.refuse(point, scope.beginRead(), 403);
      expected = scope.current(point);
    }
    if (failure === 'detail 503') heldDetail.reject(new ApiError(503, 'Unavailable'));
    else heldDetail.resolve(failure === 'wrong Agent' ? { ...detail, id: 'other' } : detail);
    if (failure === 'access 503') heldProof.reject(new ApiError(503, 'Unavailable'));
    else if (failure === 'expired proof')
      heldProof.resolve({ ...proof, revalidate_at: '2000-01-01T00:00:00Z' });
    else if (failure === 'wrong owner')
      heldProof.resolve({ ...proof, owner: { kind: 'person', is_current_person: false } });
    else heldProof.resolve(proof);
  });
  await waitFor(() => expect(view.result.current.retrying).toBe(false));
  expect(scope.current(point)).toBe(expected);
  expect(view.result.current.state.status).toBe('error');
  expect(view.result.current.personalReady).toBe(false);
  expect(readDetail).toHaveBeenCalledOnce();
  expect(readProof).toHaveBeenCalledOnce();
});
