import { describe, expect, it } from 'vitest';
import type { AgentStatus, SandboxDetail } from '../api/types';
import {
  parkedRuntimeResultFixture,
  parkedRuntimeUpdateFixture,
  sandboxFixture,
  updatingRuntimeFixture,
} from '../test/hierarchy';
import type { TreePermissions } from './Tree';
import type { TreeRowAction } from './TreeRow';
import { agentActions, type AgentActionContext } from './treeActions';

const owner = 'sandbox-owner';
const permissions: TreePermissions = {
  createWorkspace: false,
  createAgent: false,
  pauseSandbox: false,
  deleteSandbox: true,
  removeWorkspace: false,
  stopAgent: true,
  deleteAgent: true,
  exportHistory: false,
};

function parked(status: 'active' | 'paused' = 'active'): SandboxDetail {
  return { ...parkedRuntimeResultFixture(status), owner };
}

function observeOnlyParkedRevive(): SandboxDetail {
  const sandbox = parked('paused');
  return {
    ...sandbox,
    lifecycle: {
      ...sandbox.lifecycle!,
      result: { ...sandbox.lifecycle!.result!, actions: ['observe'] },
    },
  };
}

function expectDeletionBlocked(actions: TreeRowAction[], reason?: RegExp) {
  const deletion = actions.find((action) => action.id === 'delete_sandbox');
  expect(actions.some((action) => action.id === 'delete_sandbox' && !action.disabled)).toBe(false);
  if (deletion !== undefined) {
    expect(deletion.disabled).toBe(true);
    expect(deletion.reason).toEqual(expect.stringMatching(reason ?? /\S/));
  }
}

describe('parked task environment deletion eligibility', () => {
  const eligible = [
    { name: 'list-only ImageRotation', sandbox: parked() },
    { name: 'owner detail ImageRotation', sandbox: { ...parkedRuntimeUpdateFixture(), owner } },
    { name: 'Paused rollback with retire action', sandbox: parked('paused') },
  ];

  it.each(eligible)('offers a distinct environment action for $name', ({ sandbox }) => {
    for (const status of ['ready', 'working', 'paused', 'stopped', 'failed'] as const) {
      const actions = agentActions(status, permissions, { sandbox, viewerId: owner });
      const deletion = actions.find((action) => action.id === 'delete_sandbox');
      expect(deletion).toMatchObject({ label: 'Delete environment…', danger: true });
      expect(deletion?.disabled).not.toBe(true);
      expect(deletion?.reason).toBeUndefined();
      expect(actions.filter((action) => action.id === 'delete_sandbox')).toHaveLength(1);
      expect(actions.find((action) => action.id === 'delete_agent')).toMatchObject({
        label: 'Delete',
        disabled: true,
      });
      expect(actions.find((action) => action.id === 'stop_agent')).toMatchObject({
        disabled: sandbox.status !== 'active' || status === 'stopped' || status === 'failed',
      });
    }
  });

  it.each([
    { deleteSandbox: true, deleteAgent: false },
    { deleteSandbox: true, deleteAgent: true },
    { deleteSandbox: false, deleteAgent: true },
    { deleteSandbox: false, deleteAgent: false },
  ])('keeps Sandbox and Agent permissions independent: %j', (grants) => {
    const actions = agentActions(
      'working',
      { ...permissions, ...grants, stopAgent: false },
      {
        sandbox: parked(),
        viewerId: owner,
      },
    );
    const deletion = actions.find((action) => action.id === 'delete_sandbox');
    if (grants.deleteSandbox) {
      expect(deletion).toMatchObject({ label: 'Delete environment…', danger: true });
      expect(deletion?.disabled).not.toBe(true);
    } else {
      expect(deletion).toBeUndefined();
    }
    if (grants.deleteAgent) {
      expect(actions.find((action) => action.id === 'delete_agent')).toMatchObject({
        disabled: true,
      });
    } else {
      expect(actions.find((action) => action.id === 'delete_agent')).toBeUndefined();
    }
    expect(actions.find((action) => action.id === 'stop_agent')).toBeUndefined();
  });

  it.each([
    { name: 'foreign viewer', context: { sandbox: parked('paused'), viewerId: 'another-owner' } },
    { name: 'unknown viewer', context: { sandbox: parked('paused') } },
    {
      name: 'unknown owner',
      context: { sandbox: { ...parked('paused'), owner: undefined }, viewerId: owner },
    },
    {
      name: 'unknown owner and viewer',
      context: { sandbox: { ...parked('paused'), owner: undefined } },
    },
    { name: 'missing parent', context: { viewerId: owner } },
  ] satisfies { name: string; context: AgentActionContext }[])(
    'does not expose environment deletion to $name',
    ({ context }) => {
      const actions = agentActions('stopped', permissions, context);
      expect(actions.find((action) => action.id === 'delete_sandbox')).toBeUndefined();
      expect(actions.find((action) => action.id === 'delete_agent')).toMatchObject({
        disabled: true,
      });
    },
  );

  it.each([
    { sandbox: parked(), viewerId: 'another-owner' },
    { sandbox: parked() },
    { sandbox: { ...parked(), owner: undefined }, viewerId: owner },
    { sandbox: { ...parked(), owner: undefined } },
  ])('withholds environment deletion on Active rollback without owner evidence', (context) => {
    const actions = agentActions('stopped', permissions, context);
    expect(actions.find((action) => action.id === 'delete_sandbox')).toBeUndefined();
    expect(actions.find((action) => action.id === 'open_runtime_update')).toBeUndefined();
  });

  it.each(['active', 'paused'] as const)(
    'does not let %s rollback bypass stale, submission or checkpoint guards',
    (status) => {
      const sandbox = parked(status);
      const checkpoint: SandboxDetail = {
        ...sandbox,
        lifecycle: {
          ...sandbox.lifecycle!,
          pause: { allowed: false, reason: 'checkpoint_in_progress' },
        },
      };
      for (const context of [
        { sandbox, viewerId: owner, stale: true },
        { sandbox, viewerId: owner, busy: true },
        { sandbox: checkpoint, viewerId: owner },
      ]) {
        const actions = agentActions('stopped', permissions, context);
        expectDeletionBlocked(actions);
        expect(actions.find((action) => action.id === 'delete_agent')).toMatchObject({
          disabled: true,
        });
      }
    },
  );

  it('does not treat a parked Revive observation as permission to retire', () => {
    const sandbox = observeOnlyParkedRevive();
    const actions = agentActions('failed', permissions, { sandbox, viewerId: owner });
    expectDeletionBlocked(actions, /operation|resum/i);
    expect(actions.find((action) => action.id === 'delete_agent')).toMatchObject({
      disabled: true,
    });
    const retry = actions.find((action) => action.id === 'open_runtime_update');
    expect(retry).toMatchObject({ route: { kind: 'sandbox', sandboxId: sandbox.id } });
    expect(retry?.disabled).not.toBe(true);
  });

  const legacy = { ...parkedRuntimeUpdateFixture(), owner };
  const normalRotation = { ...updatingRuntimeFixture(), owner };
  it.each([
    { name: 'normal rotation', sandbox: normalRotation },
    {
      name: 'ordinary Revive',
      sandbox: {
        ...sandboxFixture('reviving'),
        owner,
        lifecycle: {
          ...sandboxFixture('reviving').lifecycle!,
          operation: {
            opId: 'revive-retry',
            opKind: 'revive_sandbox',
            phase: 'executing',
          } as const,
        },
      },
    },
    {
      name: 'historical failure after Active',
      sandbox: { ...legacy, status: 'active' as const, lifecycle: sandboxFixture().lifecycle },
    },
    {
      name: 'completed old-server request',
      sandbox: {
        ...legacy,
        runtimeUpdate: { ...legacy.runtimeUpdate!, completedAt: '2026-11-19T00:02:00Z' },
      },
    },
    {
      name: 'completed request with parked result',
      sandbox: {
        ...parked(),
        runtimeUpdate: { ...legacy.runtimeUpdate!, completedAt: '2026-11-19T00:02:00Z' },
      },
    },
    {
      name: 'old-server failure from another admission',
      sandbox: {
        ...legacy,
        runtimeUpdate: { ...legacy.runtimeUpdate!, startedAt: '2026-11-18T00:00:00Z' },
      },
    },
    { name: 'unrelated failed Sandbox', sandbox: { ...sandboxFixture('failed'), owner } },
    { name: 'healthy Active Sandbox', sandbox: { ...sandboxFixture(), owner } },
  ])('does not invent parked environment deletion for $name', ({ sandbox }) => {
    const actions = agentActions('stopped', permissions, { sandbox, viewerId: owner });
    expect(actions.find((action) => action.id === 'delete_sandbox')).toBeUndefined();
    expect(actions.find((action) => action.id === 'open_runtime_update')).toBeUndefined();
  });

  it.each(['retiring', 'retired'] as const)('keeps %s ahead of stale parked fields', (status) => {
    const actions = agentActions('failed', permissions, {
      sandbox: { ...parked(), status },
      viewerId: owner,
    });
    expectDeletionBlocked(actions);
    expect(actions.find((action) => action.id === 'open_runtime_update')).toBeUndefined();
    expect(actions.find((action) => action.id === 'delete_agent')).toMatchObject({
      disabled: true,
      reason: expect.stringMatching(/delet/i),
    });
  });

  it.each(['active', 'paused'] as const)(
    'gives %s rollback a reachable retry while preserving Agent action availability',
    (status) => {
      const sandbox = parked(status);
      const actions = agentActions(
        'working',
        { ...permissions, deleteSandbox: false },
        { sandbox, viewerId: owner },
      );
      const retry = actions.find((action) => action.id === 'open_runtime_update');
      expect(retry).toMatchObject({
        label: 'Retry runtime update',
        route: { kind: 'sandbox', sandboxId: sandbox.id },
      });
      expect(retry?.disabled).not.toBe(true);
      const stop = actions.find((item) => item.id === 'stop_agent');
      if (sandbox.status === 'active') {
        expect(stop).toMatchObject({ disabled: false });
        expect(stop?.reason).toBeUndefined();
      }
      const blockedActions =
        sandbox.status === 'active' ? ['delete_agent'] : ['stop_agent', 'delete_agent'];
      for (const id of blockedActions) {
        const action = actions.find((item) => item.id === id);
        expect(action).toMatchObject({
          disabled: true,
          reason: expect.stringContaining('Retry runtime update'),
        });
        expect(action?.reason).not.toMatch(
          /available when.*active|finish resuming|delete environment/i,
        );
      }
    },
  );

  it.each([
    {
      status: 'active',
      stale: true,
      busy: false,
      reason: /status|refresh|checking|unavailable|reconnect/i,
    },
    {
      status: 'paused',
      stale: true,
      busy: false,
      reason: /status|refresh|checking|unavailable|reconnect/i,
    },
    { status: 'active', stale: false, busy: true, reason: /action|confirm/i },
    { status: 'paused', stale: false, busy: true, reason: /action|confirm/i },
  ] as const)(
    'prioritizes stale=$stale and busy=$busy over $status rollback recovery hints',
    ({ status, stale, busy, reason }) => {
      const actions = agentActions('working', permissions, {
        sandbox: parked(status),
        viewerId: owner,
        stale,
        busy,
      });
      expectDeletionBlocked(actions);
      for (const id of ['stop_agent', 'delete_agent']) {
        const action = actions.find((item) => item.id === id);
        expect(action).toMatchObject({ disabled: true, reason: expect.stringMatching(reason) });
        expect(action?.reason).not.toMatch(/Retry runtime update|finish resuming/i);
      }
    },
  );

  it.each<AgentStatus>(['ready', 'working', 'stopped', 'failed'])(
    'preserves ordinary Agent actions for %s in an Active Sandbox',
    (status) => {
      const actions = agentActions(status, permissions, {
        sandbox: { ...sandboxFixture(), owner },
        viewerId: owner,
      });
      expect(actions.find((action) => action.id === 'delete_sandbox')).toBeUndefined();
      expect(actions.find((action) => action.id === 'open_runtime_update')).toBeUndefined();
      const terminal = status === 'stopped' || status === 'failed';
      expect(actions.find((action) => action.id === 'delete_agent')).toMatchObject({
        label: 'Delete',
        disabled: false,
      });
      expect(actions.find((action) => action.id === 'stop_agent')).toMatchObject({
        disabled: terminal,
      });
    },
  );
});
