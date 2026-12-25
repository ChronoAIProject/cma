import { expect, it } from 'vitest';
import { loadAgent } from './loadAgent.fixture';
import { agentClient } from '../test/agent';
import { affectsCurrentAgent, type ResourceChange } from './resourceChange';

it.each<ResourceChange>([
  { kind: 'pause_sandbox', sandboxId: 'sbx_1' },
  { kind: 'revive_sandbox', sandboxId: 'sbx_1' },
  { kind: 'delete_sandbox', sandboxId: 'sbx_1' },
  { kind: 'remove_workspace', workspaceId: 'wsp_1' },
  { kind: 'stop_agent', agentId: 'agt_1' },
  { kind: 'delete_agent', agentId: 'agt_1' },
])('matches only the exact current lineage for $kind', async (target) => {
  const ready = await loadAgent(agentClient(), 'agt_1', new AbortController().signal);
  expect(affectsCurrentAgent(target, ready.detail)).toBe(true);
  const unrelated = {
    ...target,
    ...('agentId' in target
      ? { agentId: 'other' }
      : 'workspaceId' in target
        ? { workspaceId: 'other' }
        : { sandboxId: 'other' }),
  };
  expect(affectsCurrentAgent(unrelated, ready.detail)).toBe(false);
  expect(affectsCurrentAgent(target, undefined)).toBe(false);
});
