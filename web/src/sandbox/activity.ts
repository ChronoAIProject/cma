import type { AgentEvent, SandboxEvent } from '../api/types';
import { eventLabel } from '../vocabulary/status';

export const activityLimit = 100;

export interface ActivityEntry {
  readonly id: string;
  readonly at: string;
  readonly message: string;
}

const statuses: Readonly<Record<string, string>> = {
  provisioning: 'Starting',
  active: 'Live',
  pausing: 'Pausing',
  paused: 'Paused',
  reviving: 'Resuming',
  rotating: 'Updating runtime',
  failed: 'Needs attention',
  retiring: 'Deleting',
  retired: 'Deleted',
  starting: 'Starting',
  ready: 'Ready',
  working: 'Working',
  waiting_approval: 'Needs approval',
  stopping: 'Stopping',
  stopped: 'Stopped',
  restarting: 'Restarting',
  deleting: 'Deleting',
  deleted: 'Deleted',
};
const sandboxKinds = new Set([
  'created',
  'workspace_created',
  'workspace_ready',
  'workspace_failed',
  'workspace_removed',
  'worktree_created',
  'worktree_removed',
  'agent_created',
  'agent_deleted',
  'credential_changed',
  'runtime_recovery_admitted',
  'runtime_recovery_quiesced',
  'revived',
  'home_restored',
  'rotated',
  'failed',
]);

function known(values: Readonly<Record<string, string>>, key: unknown): string | undefined {
  return typeof key === 'string' && Object.hasOwn(values, key) ? values[key] : undefined;
}

export function activityEntry(
  event: SandboxEvent | AgentEvent,
  source: 'sandbox' | 'agent',
): ActivityEntry | undefined {
  const timestamp = Date.parse(event.appendedAt);
  if (!Number.isFinite(timestamp) || !Number.isSafeInteger(event.seq) || event.seq < 1) return;
  const kind = event.kind;
  let message: string | undefined;
  if (
    kind.type === 'status_changed' ||
    (source === 'sandbox' && kind.type === 'agent_status_changed')
  ) {
    const label = known(statuses, kind.to);
    if (label !== undefined)
      message = `${source === 'agent' || kind.type === 'agent_status_changed' ? 'Agent' : 'Sandbox'}: ${label}`;
  } else if (source === 'sandbox' && sandboxKinds.has(kind.type)) {
    message = eventLabel(kind.type);
  } else if (source === 'agent' && kind.type === 'deleted') {
    message = 'Agent deleted';
  } else if (source === 'agent' && kind.type === 'stopped') {
    message = 'Agent stopped';
  }
  return message === undefined
    ? undefined
    : { id: `${source}-${event.seq}`, at: new Date(timestamp).toISOString(), message };
}

export function activityEntries(
  events: readonly (SandboxEvent | AgentEvent)[],
  source: 'sandbox' | 'agent',
): ActivityEntry[] {
  return events
    .flatMap((event) => {
      const entry = activityEntry(event, source);
      return entry === undefined ? [] : [entry];
    })
    .slice(-activityLimit);
}

/** Order a display copy; sequence ingestion and the retained window keep their owners. */
export function activityDisplayEntries(entries: readonly ActivityEntry[]): ActivityEntry[] {
  const identity = (id: string) => {
    const match = /^(agent|sandbox)-(\d+)$/.exec(id);
    return { source: match?.[1] ?? id, sequence: Number(match?.[2] ?? 0) };
  };
  return entries.slice(-activityLimit).sort((left, right) => {
    const byTime = Date.parse(left.at) - Date.parse(right.at);
    if (Number.isFinite(byTime) && byTime !== 0) return byTime;
    const a = identity(left.id);
    const b = identity(right.id);
    if (a.source !== b.source) return a.source < b.source ? -1 : 1;
    return a.sequence - b.sequence;
  });
}
