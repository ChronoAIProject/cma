import type { AgentStatus, SandboxStatus, WorkspaceStatus, WorktreeStatus } from '../api/types';
import { defineVocabulary } from './catalog';

export const resourceStatusWords = {
  provisioning: 'Provisioning',

  active: 'Live',
  pausing: 'Pausing',
  paused: 'Paused',
  reviving: 'Resuming',

  rotating: 'Updating runtime',
  failed: 'Needs attention',
  retiring: 'Deleting',
  retired: 'Deleted',
  preparing: 'Starting',
  ready: 'Ready',
  removing: 'Deleting',
  removed: 'Deleted',
  creating: 'Starting',
  starting: 'Starting',
  working: 'Working',
  waiting_approval: 'Needs approval',
  stopping: 'Stopping',
  stopped: 'Stopped',
  restarting: 'Restarting',
  deleting: 'Deleting',
  deleted: 'Deleted',
} as const satisfies Record<AgentStatus | SandboxStatus | WorkspaceStatus | WorktreeStatus, string>;

const resourceStatuses = defineVocabulary(resourceStatusWords, 'Unknown status');

export type StepStatusLabel =
  'Waiting' | 'In progress' | 'Done' | 'Needs you' | 'Paused' | "Didn't work";

/**
 * How a status is drawn — the shared style contracts
 *
 * - `active`: something is happening right now (an accent dot with a ping).
 * - `neutral`: settled and usable (a quiet static dot).
 * - `warning`: waiting for a person.
 * - `error`: needs attention.
 * - `muted`: ended or held; no dot, a quieter word.
 *
 * One mapping for every surface, so a word never changes colour between the
 * sidebar and the page it opens.
 */
export type StatusTone = 'active' | 'neutral' | 'warning' | 'error' | 'muted';

const tones = {
  provisioning: 'active',

  active: 'neutral',
  pausing: 'active',
  paused: 'muted',
  reviving: 'active',

  rotating: 'active',
  failed: 'error',
  retiring: 'active',
  retired: 'muted',
  preparing: 'active',
  ready: 'neutral',
  removing: 'active',
  removed: 'muted',
  creating: 'active',
  starting: 'active',
  working: 'active',
  waiting_approval: 'warning',
  stopping: 'active',
  stopped: 'muted',
  restarting: 'active',
  deleting: 'active',
  deleted: 'muted',
} as const satisfies Record<keyof typeof resourceStatusWords, StatusTone>;

export function statusTone(status: keyof typeof resourceStatusWords): StatusTone {
  return Object.hasOwn(tones, status) ? tones[status] : 'muted';
}

export const statusLabel = resourceStatuses.label;
export const statusLabelFromWire = resourceStatuses.fromWire;

const events: Readonly<Record<string, string>> = {
  created: 'Sandbox created',
  status_changed: 'Sandbox status changed',
  workspace_created: 'Workspace created',
  workspace_ready: 'Workspace ready',
  workspace_failed: 'Workspace needs attention',
  workspace_removed: 'Workspace removed',
  worktree_created: 'Worktree created',
  worktree_removed: 'Worktree removed',
  agent_created: 'Agent created',
  agent_status_changed: 'Agent status changed',
  agent_deleted: 'Agent deleted',
  credential_changed: 'Account access updated',
  runtime_recovery_admitted: 'Runtime recovery requested',
  runtime_recovery_quiesced: 'Runtime recovery prepared',
  revived: 'Sandbox resumed',
  home_restored: 'Sandbox home restored',
  rotated: 'Sandbox updated',
  failed: 'Sandbox needs attention',
};

export const eventLabel = defineVocabulary(events, 'Status updated').fromWire;

export const failureCategoryWords = {
  retryable_transient: 'Retryable failure',
  terminal_validation: 'Permanent failure',
  terminal_security: 'Security failure',
  resource_quota: 'Resource limit',
  service_not_granted: 'Service access required',
  provisioning_failed: 'Provisioning failure',
  restore_failed: 'Restore failure',
  runtime_lost: 'Runtime lost',
} as const;

export const failureCategoryLabel = defineVocabulary(
  failureCategoryWords,
  'Unknown failure category',
).fromWire;
