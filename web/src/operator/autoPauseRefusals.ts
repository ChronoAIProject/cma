/** Administrator-facing copy for backend `InactivityPauseRefusal` reason codes. */
export const AUTO_PAUSE_REFUSAL_COPY = {
  always_on: 'Marked Always on; exempt from automatic pause.',
  pending_control: 'A Sandbox lifecycle change is already in progress; retry after it settles.',
  legacy_log_agent_count:
    'Too many live Agents have legacy logs for automatic idle evaluation; review or migrate the Sandbox logs before retrying.',
  legacy_log_expected_rows:
    'Legacy log data prevents idle-state evaluation; review or migrate the Sandbox logs before retrying.',
  legacy_log_retained_rows:
    'Retained legacy log entries exceed the idle-evaluation scan limit; review or migrate the Sandbox logs before retrying.',
  legacy_log_bytes:
    'Legacy log size exceeds the idle-evaluation scan limit; review or migrate the Sandbox logs before retrying.',
  legacy_log_proof_pending:
    'Legacy log idle-state verification is still in progress; retry after verification completes.',
  legacy_log_proof_byte_limit:
    'Legacy log verification exceeded the per-Agent size limit; review or migrate the Sandbox logs before retrying.',
  legacy_log_proof_aggregate_bytes:
    'Legacy log verification exceeded the Sandbox size limit; review or migrate the Sandbox logs before retrying.',
  open_session: 'An interactive terminal or desktop session is open; no operator action is needed.',
  session_evidence_unclear:
    'Active session status could not be confirmed; retry the preview later.',
  pending_workspace_work: 'Workspace operations are still pending; no operator action is needed.',
  sandbox_not_active: 'Sandbox is not currently active; no operator action is needed.',
  invalid_runtime:
    'Sandbox runtime binding is incomplete or invalid; inspect runtime details before retrying.',
  invalid_activity_time:
    'Recorded Sandbox activity timestamp is invalid; inspect Sandbox diagnostics before retrying.',
  recent_sandbox_activity:
    'Sandbox was active within the idle threshold; no operator action is needed.',
  recent_runtime_activity:
    'Runtime was active within the idle threshold; no operator action is needed.',
  recent_workspace_activity:
    'Workspace was active within the idle threshold; no operator action is needed.',
  no_live_agents: 'No live Agents are running in this Sandbox; no operator action is needed.',
  invalid_agent_set:
    'Recorded Agent records for this Sandbox are inconsistent; inspect Sandbox diagnostics before retrying.',
  agent_not_quiet: 'An Agent is not in a quiet state; no operator action is needed.',
  missing_conversation:
    'An Agent is missing required conversation metadata; inspect Sandbox diagnostics before retrying.',
  pending_agent_work:
    'An Agent has active work, queued messages, or a pending stop; no operator action is needed.',
  pending_command:
    'An external command is still active in this Sandbox; no operator action is needed.',
  missing_log_evidence:
    'Agent activity logs are missing, so idle time cannot be verified; retry later or inspect Sandbox logs.',
  invalid_log_evidence:
    'Agent activity log records could not be verified; inspect Sandbox logs before retrying.',
  invalid_stored_evidence:
    'Stored Sandbox inactivity records could not be verified; inspect Sandbox diagnostics before retrying.',
  recent_agent_activity:
    'An Agent was active within the idle threshold; no operator action is needed.',
  pending_legacy_reuse:
    'Sandbox is waiting on legacy runtime reuse; retry after the transition completes.',
  policy_changed: 'Automatic pause settings changed during evaluation; retry the preview.',
  policy_grace:
    'Automatic pause is still within its enablement grace period; retry later or use Pause idle now to bypass grace.',
  spend_stop_lifted:
    'A platform spend stop was recently lifted; retry after normal idle timing resumes.',
  evidence_unavailable: 'Idle-state evidence is temporarily unavailable; retry the preview later.',
} as const satisfies Record<string, string>;

export const UNKNOWN_AUTO_PAUSE_REFUSAL_COPY =
  'Skipped because this Sandbox is not eligible for automatic pause right now; no operator action is available.';

export function describeAutoPauseRefusal(reason: string): string {
  const normalized = reason.trim();
  if (Object.hasOwn(AUTO_PAUSE_REFUSAL_COPY, normalized)) {
    return AUTO_PAUSE_REFUSAL_COPY[normalized as keyof typeof AUTO_PAUSE_REFUSAL_COPY];
  }
  return UNKNOWN_AUTO_PAUSE_REFUSAL_COPY;
}
