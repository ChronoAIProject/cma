import { AgentMascot } from '../brand/AgentMascot';
import type { AgentVisualAction } from '../brand/agentVisual';
import type { ResourceStatus } from '../vocabulary/status';
import styles from './AgentSurfaceStates.module.css';
import './ConversationEmpty.css';

const actions = {
  provisioning: 'preparing',
  preparing: 'preparing',
  creating: 'preparing',
  starting: 'preparing',
  rotating: 'preparing',
  active: 'ready',
  ready: 'ready',
  working: 'working',
  waiting_approval: 'question',
  pausing: 'rest',
  paused: 'rest',
  reviving: 'preparing',
  failed: 'failed',
  stopped: 'rest',
  stopping: 'rest',
  restarting: 'preparing',
  deleting: 'rest',
  retiring: 'rest',
  retired: 'rest',
  removing: 'rest',
  removed: 'rest',
  deleted: 'rest',
} satisfies Record<ResourceStatus, AgentVisualAction>;

export function ConversationEmpty({
  message,
  status = 'ready',
}: {
  readonly message: string;
  readonly status?: ResourceStatus;
}) {
  return (
    <div className={`conversation-empty ${styles.emptyStage}`}>
      <AgentMascot visual={{ action: actions[status], label: message }} size={96} decorative />
      <p className="conversation-empty__message">{message}</p>
    </div>
  );
}
