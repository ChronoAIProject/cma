verus! {

pub open spec fn refusal_place(refusal: InactivityPauseRefusal) -> int {
    match refusal {
        InactivityPauseRefusal::AlwaysOn => 0,
        InactivityPauseRefusal::PendingControl => 1,
        InactivityPauseRefusal::LegacyLogAgentCount => 2,
        InactivityPauseRefusal::LegacyLogExpectedRows => 3,
        InactivityPauseRefusal::LegacyLogRetainedRows => 4,
        InactivityPauseRefusal::LegacyLogBytes => 5,
        InactivityPauseRefusal::LegacyLogProofPending => 6,
        InactivityPauseRefusal::LegacyLogProofByteLimit => 7,
        InactivityPauseRefusal::LegacyLogProofAggregateBytes => 8,
        InactivityPauseRefusal::OpenSession => 9,
        InactivityPauseRefusal::SessionEvidenceUnclear => 10,
        InactivityPauseRefusal::PendingWorkspaceWork => 11,
        InactivityPauseRefusal::SandboxNotActive => 12,
        InactivityPauseRefusal::InvalidRuntime => 13,
        InactivityPauseRefusal::InvalidActivityTime => 14,
        InactivityPauseRefusal::RecentSandboxActivity => 15,
        InactivityPauseRefusal::RecentRuntimeActivity => 16,
        InactivityPauseRefusal::RecentWorkspaceActivity => 17,
        InactivityPauseRefusal::NoLiveAgents => 18,
        InactivityPauseRefusal::InvalidAgentSet => 19,
        InactivityPauseRefusal::AgentNotQuiet => 20,
        InactivityPauseRefusal::MissingConversation => 21,
        InactivityPauseRefusal::PendingAgentWork => 22,
        InactivityPauseRefusal::PendingCommand => 23,
        InactivityPauseRefusal::MissingLogEvidence => 24,
        InactivityPauseRefusal::InvalidLogEvidence => 25,
        InactivityPauseRefusal::InvalidStoredEvidence => 26,
        InactivityPauseRefusal::RecentAgentActivity => 27,
        InactivityPauseRefusal::PendingLegacyReuse => 28,
        InactivityPauseRefusal::PolicyChanged => 29,
        InactivityPauseRefusal::PolicyGrace => 30,
        InactivityPauseRefusal::SpendStopLifted => 31,
        InactivityPauseRefusal::EvidenceUnavailable => 32,
    }
}

pub open spec fn refusal_tag(refusal: InactivityPauseRefusal) -> Seq<char> {
    match refusal {
        InactivityPauseRefusal::AlwaysOn => "always_on"@,
        InactivityPauseRefusal::PendingControl => "pending_control"@,
        InactivityPauseRefusal::LegacyLogAgentCount => "legacy_log_agent_count"@,
        InactivityPauseRefusal::LegacyLogExpectedRows => "legacy_log_expected_rows"@,
        InactivityPauseRefusal::LegacyLogRetainedRows => "legacy_log_retained_rows"@,
        InactivityPauseRefusal::LegacyLogBytes => "legacy_log_bytes"@,
        InactivityPauseRefusal::LegacyLogProofPending => "legacy_log_proof_pending"@,
        InactivityPauseRefusal::LegacyLogProofByteLimit => "legacy_log_proof_byte_limit"@,
        InactivityPauseRefusal::LegacyLogProofAggregateBytes => "legacy_log_proof_aggregate_bytes"@,
        InactivityPauseRefusal::OpenSession => "open_session"@,
        InactivityPauseRefusal::SessionEvidenceUnclear => "session_evidence_unclear"@,
        InactivityPauseRefusal::PendingWorkspaceWork => "pending_workspace_work"@,
        InactivityPauseRefusal::SandboxNotActive => "sandbox_not_active"@,
        InactivityPauseRefusal::InvalidRuntime => "invalid_runtime"@,
        InactivityPauseRefusal::InvalidActivityTime => "invalid_activity_time"@,
        InactivityPauseRefusal::RecentSandboxActivity => "recent_sandbox_activity"@,
        InactivityPauseRefusal::RecentRuntimeActivity => "recent_runtime_activity"@,
        InactivityPauseRefusal::RecentWorkspaceActivity => "recent_workspace_activity"@,
        InactivityPauseRefusal::NoLiveAgents => "no_live_agents"@,
        InactivityPauseRefusal::InvalidAgentSet => "invalid_agent_set"@,
        InactivityPauseRefusal::AgentNotQuiet => "agent_not_quiet"@,
        InactivityPauseRefusal::MissingConversation => "missing_conversation"@,
        InactivityPauseRefusal::PendingAgentWork => "pending_agent_work"@,
        InactivityPauseRefusal::PendingCommand => "pending_command"@,
        InactivityPauseRefusal::MissingLogEvidence => "missing_log_evidence"@,
        InactivityPauseRefusal::InvalidLogEvidence => "invalid_log_evidence"@,
        InactivityPauseRefusal::InvalidStoredEvidence => "invalid_stored_evidence"@,
        InactivityPauseRefusal::RecentAgentActivity => "recent_agent_activity"@,
        InactivityPauseRefusal::PendingLegacyReuse => "pending_legacy_reuse"@,
        InactivityPauseRefusal::PolicyChanged => "policy_changed"@,
        InactivityPauseRefusal::PolicyGrace => "policy_grace"@,
        InactivityPauseRefusal::SpendStopLifted => "spend_stop_lifted"@,
        InactivityPauseRefusal::EvidenceUnavailable => "evidence_unavailable"@,
    }
}

pub open spec fn refusal_form_rule(refusal: InactivityPauseRefusal, form: (u32, &str)) -> bool {
    &&& form.0 == refusal_place(refusal)
    &&& form.1@ == refusal_tag(refusal)
}

} // verus!
