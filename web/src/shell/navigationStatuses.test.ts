import { expect, it } from 'vitest';
import type { SandboxLifecycle, SandboxStatus } from '../api/types';
import { sandboxFixture } from '../test/hierarchy';
import { sandboxStatusPresentation } from '../sandbox/presentation';
import { sandboxNavigation } from './navigationStatuses';

const statuses = {
  active: 'live',
  paused: 'paused',
  failed: 'needs_attention',
  provisioning: 'changing',

  pausing: 'changing',
  reviving: 'changing',

  rotating: 'changing',
  retiring: 'deleting',
  retired: 'hidden',
} satisfies Record<SandboxStatus, string>;

for (const status of Object.keys(statuses) as SandboxStatus[]) {
  it(`classifies ${status} with lifecycle and deletion precedence`, () => {
    const sandbox = sandboxFixture(status);
    expect(sandboxStatusPresentation(sandbox)).toMatchObject({ status, group: statuses[status] });
    expect(sandboxStatusPresentation({ status }).group).toBe(statuses[status]);
    for (const opKind of ['pause_sandbox', 'revive_sandbox', 'update_sandbox_image'] as const) {
      for (const result of ['in_progress', 'recoverable_pending', 'failed'] as const) {
        const lifecycle: SandboxLifecycle = {
          ...sandbox.lifecycle!,
          result: {
            state: result,
            operationId: 'current-operation',
            continuing: result !== 'failed',
            actions: ['observe'],
          },
          operation: { opId: 'current-operation', opKind, phase: 'executing' },
        };
        expect(sandboxStatusPresentation({ status, lifecycle }).group).toBe(
          status === 'failed' || status === 'retiring' || status === 'retired'
            ? statuses[status]
            : 'changing',
        );
        expect(sandboxStatusPresentation({ status, lifecycle }, true).group).toBe(
          status === 'retired' ? 'hidden' : 'deleting',
        );
      }
    }
    expect(sandboxStatusPresentation(sandbox, true).group).toBe(
      status === 'retired' ? 'hidden' : 'deleting',
    );
  });
}

it('excludes parked runtime updates from rotating and reviving filters while keeping them under failed', () => {
  const parked = (status: 'rotating' | 'reviving', id: string) => {
    const sandbox = sandboxFixture(status);
    const opId = 'parked-operation';
    return {
      ...sandbox,
      id,
      lifecycle: {
        ...sandbox.lifecycle!,
        operation: {
          opId,
          opKind: status === 'rotating' ? 'update_sandbox_image' : 'revive_sandbox',
          phase: 'executing',
        },
        result: {
          state: 'failed',
          code: 'runtime_update_parked',
          operationId: opId,
          continuing: false,
          actions: ['observe'],
        },
      } satisfies SandboxLifecycle,
    };
  };
  const parkedRotation = parked('rotating', 'sbx-parked-rot');
  const parkedRevive = parked('reviving', 'sbx-parked-rev');
  const activeRotation = {
    ...sandboxFixture('rotating'),
    id: 'sbx-active-rot',
    lifecycle: {
      ...sandboxFixture('rotating').lifecycle!,
      operation: {
        opKind: 'update_sandbox_image' as const,
        phase: 'executing' as const,
        opId: 'rotation-operation',
      },
      result: { state: 'in_progress' as const, continuing: true, actions: ['observe' as const] },
    },
  };
  const activeRevive = { ...sandboxFixture('reviving'), id: 'sbx-active-rev' };
  const terminalFailed = { ...sandboxFixture('failed'), id: 'sbx-failed' };
  const inventory = [parkedRotation, parkedRevive, activeRotation, activeRevive, terminalFailed];

  expect(sandboxNavigation(inventory, (item) => item, 'rotating').visible.map((s) => s.id)).toEqual(
    ['sbx-active-rot'],
  );
  expect(sandboxNavigation(inventory, (item) => item, 'reviving').visible.map((s) => s.id)).toEqual(
    ['sbx-active-rev'],
  );
  expect(sandboxNavigation(inventory, (item) => item, 'failed').visible.map((s) => s.id)).toEqual([
    'sbx-parked-rot',
    'sbx-parked-rev',
    'sbx-failed',
  ]);
  const all = sandboxNavigation(inventory, (item) => item, 'all');
  expect(
    all.groups.find((group) => group.id === 'needs_attention')?.items.map((s) => s.id),
  ).toEqual(['sbx-parked-rot', 'sbx-parked-rev', 'sbx-failed']);
  expect(all.groups.find((group) => group.id === 'changing')?.items.map((s) => s.id)).toEqual([
    'sbx-active-rot',
    'sbx-active-rev',
  ]);
});
