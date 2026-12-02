import { expect, it, vi } from 'vitest';
import type { TreePermissions } from '../shell/Tree';
import {
  agentActions,
  OPEN_SANDBOX_TO_RESUME,
  type AgentActionContext,
} from '../shell/treeActions';
import { sandboxFixture } from '../test/hierarchy';
import { agentHeaderActionHandler, agentHeaderMenu } from './headerActions';

const owner = 'local-owner';
const sandbox = { ...sandboxFixture('paused'), owner };
const permissions: TreePermissions = {
  createWorkspace: false,
  createAgent: false,
  pauseSandbox: true,
  deleteSandbox: false,
  removeWorkspace: false,
  stopAgent: false,
  deleteAgent: false,
  exportHistory: false,
};

it('offers configuration recovery in the header without Agent deletion guidance', () => {
  const context = { sandbox, viewerId: owner };
  expect(agentActions('paused', permissions, context)).toEqual([]);
  expect(agentHeaderMenu('paused', permissions, context)).toEqual([
    {
      id: OPEN_SANDBOX_TO_RESUME,
      label: 'Open Sandbox to resume',
      href: `/sandboxes/${sandbox.id}`,
    },
  ]);

  const onAction = vi.fn();
  const onOpenSandbox = vi.fn();
  agentHeaderActionHandler('agt_fixture', false, onAction, onOpenSandbox)?.(OPEN_SANDBOX_TO_RESUME);
  expect(onOpenSandbox).toHaveBeenCalledExactlyOnceWith();
  expect(onAction).not.toHaveBeenCalled();
});

it.each<{ case: string; overrides: AgentActionContext }>([
  { case: 'a different viewer', overrides: { viewerId: 'local-reader' } },
  { case: 'a stale observation', overrides: { stale: true } },
  { case: 'an action still in progress', overrides: { busy: true } },
  {
    case: 'a refused revive',
    overrides: {
      sandbox: {
        ...sandbox,
        lifecycle: { ...sandbox.lifecycle!, revive: { allowed: false } },
      },
    },
  },
])('withholds header recovery for $case', ({ overrides }) => {
  expect(
    agentHeaderMenu('paused', permissions, { sandbox, viewerId: owner, ...overrides }),
  ).toEqual([]);
});
