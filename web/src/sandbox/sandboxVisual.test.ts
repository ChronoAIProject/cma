import { expect, it } from 'vitest';
import type { SandboxStatus } from '../api/types';
import type { AgentVisualAction } from '../brand/agentVisual';
import { sandboxVisual } from './sandboxVisual';

const cases = [
  ['provisioning', 'preparing'],
  ['installing', 'preparing'],
  ['active', 'ready'],
  ['pausing', 'preparing'],
  ['paused', 'rest'],
  ['reviving', 'preparing'],
  ['credential_rotating', 'preparing'],
  ['rotating', 'preparing'],
  ['failed', 'failed'],
  ['retiring', 'rest'],
  ['retired', 'rest'],
] satisfies ReadonlyArray<readonly [SandboxStatus, AgentVisualAction]>;

it.each(cases)('presents a fresh %s environment as %s', (status, action) => {
  expect(sandboxVisual({ status }, false).action).toBe(action);
});

it('follows the current lifecycle operation before the stored status changes', () => {
  expect(
    sandboxVisual({ status: 'active', lifecycle: { operation: { purpose: 'pause' } } }, false),
  ).toMatchObject({ action: 'preparing', label: 'Pausing' });
});

it('shows a parked runtime failure instead of ongoing preparation', () => {
  const startedAt = '2026-01-01T00:00:00Z';
  expect(
    sandboxVisual(
      {
        status: 'rotating',
        lifecycle: {
          operation: { purpose: 'image_rotation', startedAt },
          result: {
            state: 'failed',
            code: 'runtime_update_parked',
            continuing: false,
            actions: [],
            startedAt,
          },
        },
      },
      false,
    ),
  ).toEqual({ action: 'failed', label: 'Runtime update needs attention' });
});

it.each(['active', 'reviving', 'failed'] as const)('treats stale %s as unknown', (status) => {
  expect(sandboxVisual({ status }, true)).toEqual(sandboxVisual(undefined, false));
  expect(sandboxVisual(undefined, false).action).toBe('rest');
});
