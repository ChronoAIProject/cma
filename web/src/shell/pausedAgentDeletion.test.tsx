import { expect, it } from 'vitest';
import { sandboxFixture } from '../test/hierarchy';
import type { TreePermissions } from './Tree';
import { agentActions, type AgentActionContext } from './treeActions';

const owner = 'local-owner';
const sandbox = { ...sandboxFixture('paused'), owner };
const permissions: TreePermissions = {
  createWorkspace: false,
  createAgent: false,
  pauseSandbox: true,
  deleteSandbox: true,
  removeWorkspace: false,
  stopAgent: true,
  deleteAgent: true,
  exportHistory: false,
};

it.each(['paused', 'stopped', 'failed'] as const)(
  'guides an owner with a %s Agent to the Sandbox for resume or cleanup',
  (status) => {
    const actions = agentActions(status, permissions, { sandbox, viewerId: owner });
    expect(actions.find(({ id }) => id === 'delete_agent')).toMatchObject({
      disabled: true,
      reason: 'Resume the Sandbox before deleting this Agent and its Worktree.',
    });
    expect(actions.find(({ id }) => id === 'open_sandbox_to_resume')).toMatchObject({
      label: 'Open Sandbox to resume',
      route: { kind: 'sandbox', sandboxId: sandbox.id },
      reason:
        'To delete the Sandbox and all its Workspaces and Agents, open its page and choose Delete Sandbox.',
    });
    expect(actions.find(({ id }) => id === 'delete_sandbox')).toBeUndefined();
  },
);

it.each([
  { name: 'missing Sandbox deletion permission', checkpoint: false, deleteSandbox: false },
  { name: 'checkpoint in progress', checkpoint: true, deleteSandbox: true },
])('offers resume without cleanup guidance for $name', ({ checkpoint, deleteSandbox }) => {
  const actions = agentActions(
    'paused',
    { ...permissions, deleteSandbox },
    {
      viewerId: owner,
      sandbox: checkpoint
        ? {
            ...sandbox,
            lifecycle: {
              ...sandbox.lifecycle!,
              checkpoint: { phase: 'capture', epoch: 1, startedAt: sandbox.createdAt },
            },
          }
        : sandbox,
    },
  );
  const resume = actions.find(({ id }) => id === 'open_sandbox_to_resume');
  expect(resume?.route).toEqual({ kind: 'sandbox', sandboxId: sandbox.id });
  expect(resume?.reason).toBeUndefined();
});

it.each<{ name: string; context: AgentActionContext; reason: string }>([
  { name: 'stale', context: { sandbox, stale: true }, reason: 'Sandbox status is unavailable.' },
  {
    name: 'busy',
    context: { sandbox, busy: true },
    reason: 'Another action is still being confirmed.',
  },
  {
    name: 'pausing',
    context: { sandbox: { ...sandboxFixture('pausing'), owner } },
    reason: 'finish pausing. Resume it before deleting this Agent and its Worktree.',
  },
  { name: 'reviving', context: { sandbox: sandboxFixture('reviving') }, reason: 'finish resuming' },
  {
    name: 'paused with an accepted resume',
    context: {
      sandbox: {
        ...sandbox,
        lifecycle: {
          ...sandbox.lifecycle!,
          operation: { purpose: 'revive', phase: 'home_restore', startedAt: sandbox.createdAt },
        },
      },
    },
    reason: 'finish resuming',
  },
  { name: 'retiring', context: { sandbox: sandboxFixture('retiring') }, reason: 'being deleted' },
])('keeps the deletion reason for a $name Sandbox', ({ context, reason }) => {
  const actions = agentActions('paused', permissions, { viewerId: owner, ...context });
  expect(actions.find(({ id }) => id === 'open_sandbox_to_resume')).toBeUndefined();
  expect(actions.find(({ id }) => id === 'delete_agent')).toMatchObject({
    disabled: true,
    reason: expect.stringContaining(reason),
  });
});

it('withholds the owner guidance without task deletion permission or parent ownership', () => {
  const contexts = [
    agentActions('paused', { ...permissions, deleteAgent: false }, { sandbox, viewerId: owner }),
    agentActions('paused', permissions, { sandbox, viewerId: 'local-reader' }),
  ];
  for (const actions of contexts)
    expect(actions.find(({ id }) => id === 'open_sandbox_to_resume')).toBeUndefined();
});

it('restores the normal task deletion action when the Sandbox is active', () => {
  const actions = agentActions('stopped', permissions, {
    sandbox: { ...sandboxFixture('active'), owner },
    viewerId: owner,
  });
  expect(actions.find(({ id }) => id === 'open_sandbox_to_resume')).toBeUndefined();
  expect(actions.find(({ id }) => id === 'delete_agent')).toMatchObject({ disabled: false });
});
