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
  scope.refuse(sandbox, old, 404);
  const denied = scope.current(sandbox)!;
  expect(scope.blocks(sandbox, old)).toBe(true);
  expect(scope.blocks(workspace, old)).toBe(false);
  expect(scope.refreshOnce('page-one', denied.generation)).toBe(true);
  expect(scope.refreshOnce('page-one', denied.generation)).toBe(false);
  expect(scope.refreshOnce('page-two', denied.generation)).toBe(true);
  scope.restore(sandbox, denied);
  scope.refuse(sandbox, old, 403);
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
