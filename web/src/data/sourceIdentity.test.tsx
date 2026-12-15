import { QueryClientProvider } from '@tanstack/react-query';
import { renderHook, waitFor } from '@testing-library/react';
import type { PropsWithChildren } from 'react';
import { expect, it, vi } from 'vitest';
import { botClient } from '../bots/fixtures.test-support';
import { useBots } from './bots';
import { createQueryClient } from './queryClient';
import { scheduledReadKey } from './readIdentity';
import { useDomainQuery } from './readScope';
import { resourceScopeId, useResourceQuery } from './resourceQuery';
import { useGatewayConsumers } from './services/topology';

it('uses the same source identity across query families and keeps it stable through rerenders', async () => {
  const cache = createQueryClient();
  const wrapper = ({ children }: PropsWithChildren) => (
    <QueryClientProvider client={cache}>{children}</QueryClientProvider>
  );
  const resourceRead = vi.fn(async () => ({ value: 'resource' }));
  const domainRead = vi.fn(async () => 'usage');
  const first = botClient();
  const replacement = botClient();
  const view = renderHook(
    ({ client }) => ({
      resource: useResourceQuery(client, { key: ['fixture'], read: resourceRead }),
      domain: useDomainQuery('usage', client, ['fixture'], domainRead),
      bots: useBots('owner', client, undefined),
      gateway: useGatewayConsumers(client, 'owner'),
    }),
    { wrapper, initialProps: { client: first } },
  );
  const ids = () => {
    const queries = cache.getQueryCache().findAll({ type: 'active' });
    const key = (family: string) =>
      queries.find(({ queryKey }) => queryKey[1] === family)?.queryKey;
    const sourcePosition = 7;
    const authorized = queries.find(({ queryKey }) => {
      const prefix = scheduledReadKey([
        'standalone',
        0,
        'manager',
        'resource',
        'resources',
        'read',
      ]);
      return prefix.every((part, index) => queryKey[index] === part);
    });
    return [
      authorized?.queryKey[sourcePosition],
      key('usage')?.[4],
      key('bots')?.[3],
      key('gateway-consumers')?.[4],
    ];
  };

  await waitFor(() => expect(view.result.current.resource.state.status).toBe('ready'));
  await waitFor(() => expect(view.result.current.gateway.busy).toBe(false));
  const firstId = resourceScopeId(first);
  expect(ids()).toEqual([firstId, firstId, firstId, firstId]);

  view.rerender({ client: first });
  expect(ids()).toEqual([firstId, firstId, firstId, firstId]);
  expect(resourceRead).toHaveBeenCalledOnce();
  expect(domainRead).toHaveBeenCalledOnce();
  expect(first.bots.list).toHaveBeenCalledTimes(2);

  view.rerender({ client: replacement });
  const replacementId = resourceScopeId(replacement);
  expect(replacementId).not.toBe(firstId);
  expect(ids()).toEqual([replacementId, replacementId, replacementId, replacementId]);
  await waitFor(() => expect(view.result.current.gateway.busy).toBe(false));
  await waitFor(() => expect(view.result.current.resource.state.status).toBe('ready'));
  expect(replacement.bots.list).toHaveBeenCalledTimes(2);
  expect(resourceRead).toHaveBeenCalledTimes(2);
  expect(domainRead).toHaveBeenCalledTimes(2);
});

it('assigns one identity per object and represents an absent source as null', () => {
  const first = {};
  const second = {};
  expect(resourceScopeId(undefined)).toBeNull();
  expect(resourceScopeId(first)).not.toBe(resourceScopeId(second));
  expect(resourceScopeId(first)).toBe(resourceScopeId(first));
});
