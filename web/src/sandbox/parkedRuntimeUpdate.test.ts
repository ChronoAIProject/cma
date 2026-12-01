import { expect, it } from 'vitest';
import { sandboxFixture, workspaceFixture } from '../test/hierarchy';
import type { SandboxDetail } from '../api/types';
import { sandboxHasParkedRuntimeUpdate } from './parkedRuntimeUpdate';
import { sandboxDeletionReason } from './deletionEligibility';
import { taskPresentation } from '../shell/taskPresentation';
import { sandboxNavigation } from '../shell/navigationStatuses';
import { sandboxStatusPresentation } from './presentation';
import { sandboxChildrenAvailable, sandboxRefreshDelay } from './lifecycle';

function parkedRuntimeResultFixture(
  opKind: 'update_sandbox_image' | 'revive_sandbox' = 'update_sandbox_image',
): SandboxDetail {
  const sandbox = sandboxFixture(opKind === 'revive_sandbox' ? 'reviving' : 'rotating');
  const opId = 'update-operation';
  return {
    ...sandbox,
    lifecycle: {
      ...sandbox.lifecycle!,
      operation: { opId, opKind, phase: 'executing' },
      result: {
        state: 'failed',
        code: 'runtime_update_parked',
        operationId: opId,
        startedAt: sandbox.updatedAt,
        continuing: false,
        actions: ['observe'],
      },
    },
  };
}

const failedUpdate = {
  currentVersion: 'image-before',
  latestVersion: 'image-after',
  targetVersion: 'image-after',
  updateAvailable: true,
  state: 'failed',
  canUpdate: true,
  schedule: { timezone: 'Asia/Singapore', localTime: '02:00' },
  preservesHome: true,
} as const;

it.each([
  ['claim_prepared_sandbox', 'provisioning', 'changing'],
  ['provision_sandbox', 'provisioning', 'changing'],
  ['pause_sandbox', 'pausing', 'changing'],
  ['revive_sandbox', 'reviving', 'changing'],
  ['update_sandbox_image', 'rotating', 'changing'],
  ['retire_sandbox', 'retiring', 'deleting'],
] as const)('presents the transition for %s', (opKind, status, group) => {
  const lifecycle = { operation: { opId: 'current', opKind } };
  expect(sandboxStatusPresentation({ status: 'active', lifecycle })).toMatchObject({
    status,
    group,
  });
  expect(sandboxStatusPresentation({ status: 'failed', lifecycle }).status).toBe('failed');
  expect(sandboxStatusPresentation({ status: 'retired', lifecycle }).status).toBe('retired');
});

it.each(['update_sandbox_image', 'revive_sandbox'] as const)(
  'uses the list result for parked %s without detail-only runtime metadata',
  (opKind) => {
    const sandbox = parkedRuntimeResultFixture(opKind);
    expect(sandboxStatusPresentation(sandbox)).toMatchObject({
      status: sandbox.status,
      group: 'needs_attention',
      label: 'Runtime update needs attention',
      tone: 'error',
    });
    expect(sandboxChildrenAvailable(sandbox)).toBe(false);
    expect(sandboxRefreshDelay(sandbox)).toBeGreaterThanOrEqual(5000);
  },
);

it('requires a current parked result alongside a failed runtime update', () => {
  const base = { ...parkedRuntimeResultFixture(), runtimeUpdate: failedUpdate };
  expect(sandboxHasParkedRuntimeUpdate(base)).toBe(true);
  for (const sandbox of [
    { ...base, status: 'active' as const },
    { ...base, lifecycle: { ...base.lifecycle!, operation: undefined } },
    {
      ...base,
      lifecycle: {
        ...base.lifecycle!,
        operation: { ...base.lifecycle!.operation!, opKind: 'revive_sandbox' as const },
      },
    },
    { ...base, runtimeUpdate: { ...base.runtimeUpdate, completedAt: base.updatedAt } },
    { ...base, lifecycle: { ...base.lifecycle!, result: undefined } },
  ])
    expect(sandboxHasParkedRuntimeUpdate(sandbox)).toBe(false);
});

it('ignores stale admission results and clears attention on an accepted running receipt', () => {
  const base = parkedRuntimeResultFixture();
  for (const result of [
    { ...base.lifecycle!.result!, operationId: undefined },
    { ...base.lifecycle!.result!, operationId: 'previous-operation' },
    { ...base.lifecycle!.result!, continuing: true },
    { ...base.lifecycle!.result!, state: 'in_progress' as const },
    { ...base.lifecycle!.result!, code: 'lifecycle_failed' },
  ])
    expect(
      sandboxHasParkedRuntimeUpdate({ ...base, lifecycle: { ...base.lifecycle!, result } }),
    ).toBe(false);
  const resumed = {
    ...base,
    runtimeUpdate: { ...failedUpdate, state: 'updating' as const },
  };
  expect(sandboxHasParkedRuntimeUpdate(resumed)).toBe(false);
  expect(sandboxRefreshDelay(resumed)).toBe(1500);
  expect(sandboxRefreshDelay(base, true)).toBe(5000);
  expect(sandboxStatusPresentation(base, true).group).toBe('deleting');
  for (const status of ['retired', 'retiring', 'failed'] as const) {
    expect(sandboxHasParkedRuntimeUpdate({ ...base, status })).toBe(false);
  }
});

it('groups a fresh inventory result without fetching details and preserves task history', () => {
  const base = parkedRuntimeResultFixture('revive_sandbox');
  const groups = sandboxNavigation([base], (value) => value, 'all').groups;
  expect(groups.find((group) => group.id === 'needs_attention')?.items).toEqual([base]);
  expect(groups.find((group) => group.id === 'changing')?.items).toEqual([]);
  expect(sandboxNavigation([base], (value) => value, 'failed').visible).toEqual([base]);
  for (const [taskStatus, presentedStatus, label] of [
    ['completed', 'completed', 'Turn ended'],
    ['stopped', 'interrupted', 'Response interrupted'],
    ['failed', 'failed', 'Failed'],
    ['working', 'needs_attention', 'Needs attention'],
  ] as const) {
    const agent = { ...workspaceFixture().agents[0]!, taskStatus };
    const task = taskPresentation(agent, base, 'fresh');
    expect(task?.status).toBe(presentedStatus);
    expect(task?.label).toBe(label);
    expect(task?.showRunningTime).toBe(false);
    expect(task?.parentNotice).toBe('Runtime update failed');
  }
  const stoppedAgent = {
    ...workspaceFixture().agents[0]!,
    status: 'stopped',
    taskStatus: 'stopped',
  } as const;
  expect(taskPresentation(stoppedAgent, base, 'fresh')).toMatchObject({
    status: 'stopped',
    label: 'Stopped',
    parentNotice: 'Runtime update failed',
  });
});

it.each(['update_sandbox_image', 'revive_sandbox'] as const)(
  'requires the current server retire action to delete during parked %s',
  (opKind) => {
    const base = parkedRuntimeResultFixture(opKind);
    expect(sandboxDeletionReason(base)).toContain('Wait');
    const allowed = {
      ...base,
      lifecycle: {
        ...base.lifecycle!,
        result: { ...base.lifecycle!.result!, actions: ['observe', 'retire'] as const },
      },
    };
    expect(sandboxDeletionReason(allowed)).toBeUndefined();
    expect(sandboxDeletionReason(allowed, { stale: true })).toContain('Checking');
    expect(sandboxDeletionReason(allowed, { busy: true })).toContain('Wait');
  },
);

it.each([
  ['provisioning', 'claim_prepared_sandbox'],
  ['provisioning', 'provision_sandbox'],
  ['pausing', 'pause_sandbox'],
  ['reviving', 'revive_sandbox'],
] as const)('requires the current server retire action while %s with %s', (status, opKind) => {
  const base = sandboxFixture(status);
  const operation = { opId: 'current-operation', opKind, phase: 'executing' } as const;
  const result = {
    state: 'in_progress',
    continuing: true,
    operationId: operation.opId,
    actions: ['observe', 'retire'],
  } as const;
  const sandbox = { ...base, lifecycle: { ...base.lifecycle!, operation, result } };

  expect(sandboxDeletionReason(sandbox, { lifecycleBusy: true })).toBeUndefined();
  for (const unavailableResult of [
    { ...result, actions: ['observe'] as const },
    { ...result, operationId: undefined },
    { ...result, operationId: 'previous-operation' },
  ]) {
    expect(
      sandboxDeletionReason({
        ...sandbox,
        lifecycle: { ...sandbox.lifecycle, result: unavailableResult },
      }),
    ).toBeDefined();
  }
});

it('allows Delete for a stalled rotation with current server retirement authority', () => {
  const base = parkedRuntimeResultFixture();
  const stalled = {
    ...base,
    lifecycle: {
      ...base.lifecycle!,
      result: {
        ...base.lifecycle!.result!,
        state: 'recoverable_pending' as const,
        continuing: true,
        code: 'runtime_update_stalled',
        actions: ['observe', 'retire'] as const,
      },
    },
  };
  expect(sandboxDeletionReason(stalled, { lifecycleBusy: true })).toBeUndefined();
  expect(sandboxDeletionReason(stalled, { busy: true })).toContain('Wait');
  expect(sandboxDeletionReason(stalled, { stale: true })).toContain('Checking');
  for (const result of [
    { ...stalled.lifecycle.result, actions: ['observe'] as const },
    { ...stalled.lifecycle.result, operationId: undefined },
    { ...stalled.lifecycle.result, operationId: 'previous-operation' },
    { ...stalled.lifecycle.result, code: 'lifecycle_wait_exceeded' },
    { ...stalled.lifecycle.result, state: 'failed' as const },
    { ...stalled.lifecycle.result, continuing: false },
  ]) {
    expect(
      sandboxDeletionReason({ ...stalled, lifecycle: { ...stalled.lifecycle, result } }),
    ).toContain('Wait');
  }
});
