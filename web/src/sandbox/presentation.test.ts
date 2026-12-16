import { expect, it } from 'vitest';
import type { SandboxStatus } from '../api/types';
import type { StatusTone } from '../vocabulary/status';
import { sandboxStatusPresentation } from './presentation';

const cases = [
  ['provisioning', 'Starting', 'active'],
  ['active', 'Running', 'neutral'],
  ['pausing', 'Pausing', 'active'],
  ['paused', 'Paused', 'muted'],
  ['reviving', 'Resuming', 'active'],
  ['rotating', 'Updating environment', 'active'],
  ['failed', 'Needs attention', 'error'],
  ['retiring', 'Deleting', 'active'],
  ['retired', 'Deleted', 'muted'],
] satisfies ReadonlyArray<readonly [SandboxStatus, string, StatusTone]>;

it.each(cases)('labels a confirmed %s environment as %s', (status, label, tone) => {
  expect(sandboxStatusPresentation({ status })).toMatchObject({ label, tone });
});

it('follows the current lifecycle operation before the stored status changes', () => {
  expect(
    sandboxStatusPresentation({
      status: 'active',
      lifecycle: { operation: { opId: 'pause', opKind: 'pause_sandbox' } },
    }),
  ).toMatchObject({ status: 'pausing', label: 'Pausing', tone: 'active' });
});

it.each(['active', 'paused'] as const)(
  'shows a parked runtime failure on a settled %s Sandbox',
  (status) => {
    expect(
      sandboxStatusPresentation({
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
      }),
    ).toMatchObject({ group: 'needs_attention', label: 'Update needs attention', tone: 'error' });
  },
);
