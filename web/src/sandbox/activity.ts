import type { AgentEvent, SandboxEvent } from '../api/types';
import { environmentStatusWord, eventLabel, statusLabel } from '../vocabulary/status';

export const activityLimit = 100;

export interface ActivityEntry {
  readonly id: string;
  readonly at: string;
  readonly message: string;
  readonly agentId?: string;
}

const statuses: Readonly<Record<string, string>> = {
  provisioning: 'Starting',
  active: 'Live',
  pausing: 'Pausing',
  paused: 'Paused',
  reviving: 'Resuming',
  rotating: 'Resuming',
  failed: 'Needs attention',
  retiring: 'Deleting',
  retired: 'Deleted',
  starting: 'Starting',
  ready: 'Ready',
  working: 'Working',
  waiting_approval: 'Needs approval',
  stopping: statusLabel('stopping'),
  stopped: 'Stopped',
  restarting: statusLabel('restarting'),
  deleting: statusLabel('deleting'),
  deleted: 'Deleted',
};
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
  let agentId: string | undefined;
  if (
    kind.type === 'status_changed' ||
    (source === 'sandbox' && kind.type === 'agent_status_changed')
  ) {
    const agentTransition = source === 'sandbox' && kind.type === 'agent_status_changed';
    if (agentTransition && typeof kind.agent_id === 'string')
      agentId = kind.agent_id.trim() || undefined;
    const label =
      source === 'sandbox' && !agentTransition
        ? environmentStatusWord(kind.to)
        : known(statuses, kind.to);
    if (label !== undefined) {
      message =
        agentId !== undefined
          ? label
          : source === 'sandbox'
            ? `${eventLabel(kind.type)} · ${label}`
            : `Agent: ${label}`;
    } else if (source === 'sandbox') message = eventLabel(kind.type);
  } else if (source === 'sandbox') {
    message =
      'credentialRenewalRequiresApproval' in event && event.credentialRenewalRequiresApproval
        ? 'Tools need your approval again'
        : eventLabel(kind.type);
  } else if (source === 'agent' && kind.type === 'deleted') {
    message = 'Agent deleted';
  } else if (source === 'agent' && kind.type === 'stopped') {
    message = 'Agent stopped';
  }
  return message === undefined
    ? undefined
    : {
        id: `${source}-${event.seq}`,
        at: new Date(timestamp).toISOString(),
        message,
        ...(agentId === undefined ? {} : { agentId }),
      };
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
export function activityDisplayEntries(
  entries: readonly ActivityEntry[],
  limit = activityLimit,
): ActivityEntry[] {
  const identity = (id: string) => {
    const match = /^(agent|sandbox)-(\d+)$/.exec(id);
    return { source: match?.[1] ?? id, sequence: Number(match?.[2] ?? 0) };
  };
  return entries.slice(-limit).sort((left, right) => {
    const byTime = Date.parse(left.at) - Date.parse(right.at);
    if (Number.isFinite(byTime) && byTime !== 0) return byTime;
    const a = identity(left.id);
    const b = identity(right.id);
    if (a.source !== b.source) return a.source < b.source ? -1 : 1;
    return a.sequence - b.sequence;
  });
}
