//! The stored form of a pause refusal.
use super::InactivityPauseRefusal;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("refusal_form_spec.rs");

// Rule — Every refusal has its own place in the stored order and its own tag.
#[cfg_attr(verus_keep_ghost, verus_spec(form => ensures refusal_form_rule(refusal, form)))]
pub const fn refusal_form(refusal: InactivityPauseRefusal) -> (u32, &'static str) {
    use InactivityPauseRefusal::*;
    match refusal {
        AlwaysOn => (0, "always_on"),
        PendingControl => (1, "pending_control"),
        LegacyLogAgentCount => (2, "legacy_log_agent_count"),
        LegacyLogExpectedRows => (3, "legacy_log_expected_rows"),
        LegacyLogRetainedRows => (4, "legacy_log_retained_rows"),
        LegacyLogBytes => (5, "legacy_log_bytes"),
        LegacyLogProofPending => (6, "legacy_log_proof_pending"),
        LegacyLogProofByteLimit => (7, "legacy_log_proof_byte_limit"),
        LegacyLogProofAggregateBytes => (8, "legacy_log_proof_aggregate_bytes"),
        OpenSession => (9, "open_session"),
        SessionEvidenceUnclear => (10, "session_evidence_unclear"),
        PendingWorkspaceWork => (11, "pending_workspace_work"),
        SandboxNotActive => (12, "sandbox_not_active"),
        InvalidRuntime => (13, "invalid_runtime"),
        InvalidActivityTime => (14, "invalid_activity_time"),
        RecentSandboxActivity => (15, "recent_sandbox_activity"),
        RecentRuntimeActivity => (16, "recent_runtime_activity"),
        RecentWorkspaceActivity => (17, "recent_workspace_activity"),
        NoLiveAgents => (18, "no_live_agents"),
        InvalidAgentSet => (19, "invalid_agent_set"),
        AgentNotQuiet => (20, "agent_not_quiet"),
        MissingConversation => (21, "missing_conversation"),
        PendingAgentWork => (22, "pending_agent_work"),
        PendingCommand => (23, "pending_command"),
        MissingLogEvidence => (24, "missing_log_evidence"),
        InvalidLogEvidence => (25, "invalid_log_evidence"),
        InvalidStoredEvidence => (26, "invalid_stored_evidence"),
        RecentAgentActivity => (27, "recent_agent_activity"),
        PendingLegacyReuse => (28, "pending_legacy_reuse"),
        PolicyChanged => (29, "policy_changed"),
        PolicyGrace => (30, "policy_grace"),
        SpendStopLifted => (31, "spend_stop_lifted"),
        EvidenceUnavailable => (32, "evidence_unavailable"),
    }
}
