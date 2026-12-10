import type { AgentDetail, SandboxDetail } from '../api/types';
import { sandboxLifecycle as decodeLifecycle } from '../api-client/instances/lifecycle';
import { sandboxLifecycle } from '../api/rest/hierarchy';
import observations from '../../../api/crates/layer1-public/tests/fixtures/sandbox-lifecycle-observations.json';
import { AGENT_DETAIL } from './agent';
import { sandboxFixture } from './hierarchy';

export const BOOTSTRAP_AGENT: AgentDetail = {
  ...AGENT_DETAIL,
  status: 'starting',
  readyAt: undefined,
  bootstrap: { operationId: 'operation-one', sandboxId: 'sbx_1', workspaceId: 'wsp_1' },
  workspace: { ...AGENT_DETAIL.workspace, status: 'preparing', resolvedCommit: undefined },
  worktree: { ...AGENT_DETAIL.worktree, status: 'creating', baseCommit: '' },
  sandbox: { ...AGENT_DETAIL.sandbox, status: 'provisioning' },
  firstMessage: { state: 'queued', queuedAt: AGENT_DETAIL.createdAt },
};

export function bootstrapSandbox(
  opKind: 'claim_prepared_sandbox' | 'provision_sandbox' = 'provision_sandbox',
): SandboxDetail {
  const observation = observations.find((value) => value.operation?.op_kind === opKind);
  if (observation === undefined) throw new Error(`Missing public ${opKind} observation`);
  return {
    ...sandboxFixture('provisioning'),
    owner: 'alice',
    runtimeVersion: undefined,
    lifecycle: sandboxLifecycle(
      decodeLifecycle({
        pause: { allowed: false },
        revive: { allowed: false },
        operation: observation.operation,
      }),
    ),
  };
}

export function checkpointHeldSandbox(): SandboxDetail {
  const observation = observations.find(
    (value) => value.status === 'active' && value.pause?.reason === 'checkpoint_in_progress',
  );
  if (observation === undefined) throw new Error('Missing public checkpoint hold observation');
  return {
    ...sandboxFixture('active'),
    lifecycle: sandboxLifecycle(
      decodeLifecycle({
        pause: observation.pause,
        revive: { allowed: false, reason: 'not_paused' },
        operation: observation.operation,
      }),
    ),
  };
}
