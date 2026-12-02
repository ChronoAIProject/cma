import { expect, it } from 'vitest';
import type { SandboxStatus } from '../api/types';
import type { AgentVisualAction } from '../brand/agentVisual';
import { sandboxVisual } from './sandboxVisual';

const cases = [
  ['provisioning', 'preparing'],
  ['active', 'ready'],
  ['pausing', 'preparing'],
  ['paused', 'rest'],
  ['reviving', 'preparing'],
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
    sandboxVisual(
      { status: 'active', lifecycle: { operation: { opId: 'pause', opKind: 'pause_sandbox' } } },
      false,
    ),
  ).toMatchObject({ action: 'preparing', label: 'Pausing' });
});

it.each(['active', 'paused'] as const)(
  'shows a parked runtime failure on a settled %s Sandbox',
  (status) => {
    expect(
      sandboxVisual(
        {
          status,
          lifecycle: {
            result: {
              state: 'failed',
              code: 'runtime_update_parked',
              continuing: false,
              actions: [],
              operationId: 'update',
            },
          },
        },
        false,
      ),
    ).toEqual({ action: 'failed', label: 'Runtime update needs attention' });
  },
);

it.each(['active', 'reviving', 'failed'] as const)('treats stale %s as unknown', (status) => {
  expect(sandboxVisual({ status }, true)).toEqual(sandboxVisual(undefined, false));
  expect(sandboxVisual(undefined, false).action).toBe('rest');
});
