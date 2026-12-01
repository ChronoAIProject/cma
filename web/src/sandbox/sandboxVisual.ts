import type { SandboxStatus } from '../api/types';
import type { AgentVisual, AgentVisualAction } from '../brand/agentVisual';
import { sandboxStatusPresentation, type SandboxStatusObservation } from './presentation';

const actions = {
  provisioning: 'preparing',
  installing: 'preparing',
  active: 'ready',
  pausing: 'preparing',
  paused: 'rest',
  reviving: 'preparing',
  credential_rotating: 'preparing',
  rotating: 'preparing',
  failed: 'failed',
  retiring: 'rest',
  retired: 'rest',
} satisfies Record<SandboxStatus, AgentVisualAction>;

export function sandboxVisual(
  observation: SandboxStatusObservation | undefined,
  stale: boolean,
): Pick<AgentVisual, 'action' | 'label'> {
  if (stale || observation === undefined || !Object.hasOwn(actions, observation.status))
    return { action: 'rest', label: 'Sandbox status unavailable' };

  const { status, group, label } = sandboxStatusPresentation(observation);
  return { action: group === 'needs_attention' ? 'failed' : actions[status], label };
}
