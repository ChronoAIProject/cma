import type { ReactNode } from 'react';
import { toneDot } from '../ui/Badge';
import { statusLabel, statusTone } from '../vocabulary/status';
import { AgentMascot, type AgentMascotSize } from '../brand/AgentMascot';
import { agentVisual, type AgentVisualAction } from '../brand/agentVisual';
import type { AgentStatus, SandboxSummary } from '../api/types';
import type { TaskPresentation } from './taskPresentation';
import type { TaskStatus } from './taskStatus';
import type { StatusTone } from '../vocabulary/status';
import './Tree.css';

interface ObservedPresentation {
  readonly label: string;
  readonly tone: StatusTone;
}

/** A row's status word with its dot from the shared tone (§12.1), then any facts. */
export function stateMeta(
  status: Parameters<typeof statusLabel>[0],
  extra?: ReactNode,
  observation?: ObservedPresentation,
) {
  const tone = observation?.tone ?? statusTone(status);
  return (
    <>
      <span className="tree-row__state" data-tone={tone}>
        {toneDot(tone)}
        {observation?.label ?? statusLabel(status)}
      </span>
      {extra}
    </>
  );
}

const taskActions = {
  loading: 'preparing',
  not_started: 'ready',
  completed: 'ready',
  task_accepted: 'love',
  needs_attention: 'question',
  working: 'working',
  waiting_approval: 'question',
  starting: 'preparing',
  stopping: 'rest',
  restarting: 'preparing',
  deleting: 'rest',
  pausing: 'rest',
  paused: 'rest',
  interrupted: 'rest',
  stopped: 'rest',
  failed: 'failed',
  unknown: 'rest',
} satisfies Record<TaskStatus, AgentVisualAction>;

export function agentListAction(
  status: AgentStatus | undefined,
  sandbox: SandboxSummary,
  task?: TaskPresentation,
) {
  if (task && task.parentNotice === undefined) return taskActions[task.status];
  return agentVisual({ status, sandbox, task: task?.status }).action;
}

export function agentSignal(
  action: AgentVisualAction,
  label: string,
  size: AgentMascotSize,
  color?: string,
) {
  return (
    <span className="tree-row__signal" aria-hidden="true" title={label}>
      <AgentMascot visual={{ action, label }} size={size} decorative />
      {color ? (
        <span className="tree-row__signal-color" style={{ backgroundColor: color }} />
      ) : null}
    </span>
  );
}

export function activityLabel(value: string, now = Date.now()): string {
  const elapsed = Math.max(0, now - Date.parse(value));
  if (!Number.isFinite(elapsed)) return 'Unknown activity';
  if (elapsed < 60_000) return 'Now';
  if (elapsed < 3_600_000) return `${String(Math.floor(elapsed / 60_000))}m`;
  if (elapsed < 86_400_000) return `${String(Math.floor(elapsed / 3_600_000))}h`;
  return `${String(Math.floor(elapsed / 86_400_000))}d`;
}

export function treeChildrenId(prefix: string, kind: 'sandbox' | 'workspace', id: string): string {
  const token = id.replace(/[^A-Za-z0-9-]/g, (char) =>
    char === '_' ? '__' : `_${char.codePointAt(0)!.toString(16)}_`,
  );
  return `${prefix}-${kind}-${token}`;
}
