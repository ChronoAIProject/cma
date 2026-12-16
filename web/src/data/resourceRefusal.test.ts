import { ApiError } from '@cma/client';
import { expect, it } from 'vitest';
import { createQueryClient } from './queryClient';
import { clearResourceRefusals, resourceRefusals, resourceRefusalStatus } from './resourceRefusal';

it('classifies only definitive loss of view access as resource refusal', () => {
  for (const status of [401, 403, 404, 410])
    expect(resourceRefusalStatus(new ApiError(status, 'refused'))).toBe(status);
  for (const status of [409, 429, 500, 503])
    expect(resourceRefusalStatus(new ApiError(status, 'failed'))).toBeUndefined();
  expect(resourceRefusalStatus(new TypeError('offline'))).toBeUndefined();
});

it('keeps old publications fenced after a newer recheck restores only its resource', () => {
  const client = createQueryClient();
  const scope = resourceRefusals(client, 'viewer', 1, 2);
  const sandbox = ['sandbox', 'same-id'] as const;
  const workspace = ['workspace', 'same-id'] as const;
  const old = scope.snapshot();
  const olderRead = scope.beginRead();
  scope.refuse(sandbox, scope.beginRead(), 404);
  const denied = scope.current(sandbox)!;
  expect(scope.blocks(sandbox, old)).toBe(true);
  expect(scope.blocks(workspace, old)).toBe(false);
  expect(scope.refreshProjection('page-one', [sandbox], old)).toBe(true);
  expect(scope.refreshProjection('page-one', [sandbox], old)).toBe(false);
  expect(scope.refreshProjection('page-two', [sandbox], old)).toBe(true);
  scope.restore(sandbox, denied, scope.beginRead());
  scope.refuse(sandbox, olderRead, 403);
  expect(scope.refreshProjection('page-one', [], denied.generation)).toBe(true);
  expect(scope.blocks(sandbox, old)).toBe(true);
  expect(scope.blocks(sandbox, scope.snapshot())).toBe(false);
  for (const other of [
    resourceRefusals(client, 'other', 1, 2),
    resourceRefusals(client, 'viewer', 2, 2),
    resourceRefusals(client, 'viewer', 1, 3),
    resourceRefusals(createQueryClient(), 'viewer', 1, 2),
  ])
    expect(other.blocks(sandbox, other.snapshot())).toBe(false);
  clearResourceRefusals(client);
  expect(scope.blocks(sandbox, scope.snapshot())).toBe(true);
  expect(resourceRefusals(client, 'viewer', 1, 2).current(sandbox)).toBeUndefined();
});

it('updates the refusal fence without refreshing an already withdrawn projection again', () => {
  const scope = resourceRefusals(createQueryClient(), 'viewer', 1, 2);
  const agent = ['agent', 'target'] as const;
  scope.refuse(agent, scope.beginRead(), 404);
  const refusal = scope.current(agent)!;
  expect(scope.refreshProjection('inventory', [agent], 0)).toBe(true);
  const held = scope.beginRead();
  scope.refuse(agent, scope.beginRead(), 403);
  expect(scope.current(agent)).toMatchObject({ status: 403, withdrawn: true });
  expect(scope.restore(agent, refusal, held)).toBeUndefined();
  expect(scope.refreshProjection('inventory', [], refusal.generation)).toBe(false);
});
