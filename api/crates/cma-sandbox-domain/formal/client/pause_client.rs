use cma_sandbox_domain::pause::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub fn check_keep_alive_rule() {
    let result = InactivityPauseCause::PlatformSpendStop.honours_keep_alive();
    assert(!result); // checks keep_alive_rule with check_keep_alive_rule in pause_cases::keep_alive_rule
}

pub fn check_inactivity_time_rule() {
    let result = inactivity_time_refusal(Some(120), Some(60), 60, 60, 3600);
    assert(result == Some(QuietRefusal::RecentSandboxActivity)); // checks inactivity_time_rule with check_inactivity_time_rule in pause_cases::inactivity_time_rule
}

pub fn check_quiet_header_rule() {
    let result = quiet_header(true, false, 0, true);
    assert(result == Some(QuietRefusal::InvalidRuntime)); // checks quiet_header_rule with check_quiet_header_rule in pause_cases::quiet_header_rule
}

pub fn check_conversation_rule(identity: &str, generation: u64, last_seq: u64) {
    let result = complete_conversation(Some(identity), Some(generation), last_seq);
    assert(result ==> identity.spec_bytes().len() <= 512 && generation > 0 && last_seq > 0); // checks conversation_rule with check_conversation_rule in pause_cases::conversation_rule
    let admitted = complete_conversation(Some("c"), Some(1), 1);
    let refused = complete_conversation(Some("c"), Some(0), 1);
    proof {
        reveal_strlit("c");
        assert("c"@[0] == 'c');
        vstd::string::is_ascii_spec_bytes("c");
    }
    assert(admitted && !refused);
}

pub fn check_quiet_agent_rule() {
    let result = quiet_agent(true, true, None, true, false, false, true, true);
    assert(result == Some(QuietRefusal::PendingAgentWork)); // checks quiet_agent_rule with check_quiet_agent_rule in pause_cases::quiet_agent_rule
}

pub fn check_quiet_log_rule() {
    let result = quiet_log("agent", 1, None, 2, 1);
    assert(result == Some(QuietRefusal::MissingLogEvidence)); // checks quiet_log_rule with check_quiet_log_rule in pause_cases::quiet_log_rule
}

pub fn check_roster_entry_rule() {
    let result = roster_entry_valid("sandbox", "sandbox", false);
    assert(!result); // checks roster_entry_rule with check_roster_entry_rule in pause_cases::roster_entry_rule
}

pub fn check_pause_store_rule() {
    let result = pause_store_eligible(false, 0, false, true);
    assert(!result); // checks pause_store_rule with check_pause_store_rule in pause_cases::pause_store_rule
}

pub fn check_keep_alive_policy_rule() {
    let result = keep_alive_policy(Some(true), true);
    assert(result == KeepAlivePolicy::ExplicitKeepAlive); // checks keep_alive_policy_rule with check_keep_alive_policy_rule in pause_cases::keep_alive_policy_rule
}

pub fn check_agentless_child_rule() {
    let result = agentless_child("sandbox", "owner", "sandbox", "owner", false, true, false, Some(1), false);
    assert(result == AgentlessChild::PendingWork); // checks agentless_child_rule with check_agentless_child_rule in pause_cases::agentless_child_rule
}

pub fn check_activity_age_rule() {
    let result = activity_old_enough(120, 60, 60);
    assert(!result); // checks activity_age_rule with check_activity_age_rule in pause_cases::activity_age_rule
}

pub fn check_pause_policy_rule() {
    let result = pause_policy_refusal(Some(4), 5, true, true, 60, 60, None, None, InactivityPauseCause::Inactivity);
    assert(result == Some(PolicyRefusal::Changed)); // checks pause_policy_rule with check_pause_policy_rule in pause_cases::pause_policy_rule
}

pub fn check_agentless_workspace_rule() {
    let result = agentless_workspace("s", "o", "s", "o", true, WorkspaceSettlement::Removed(None));
    assert(result == AgentlessWorkspace::MissingTime); // checks agentless_workspace_rule with check_agentless_workspace_rule in pause_cases::agentless_workspace_rule
}

pub fn check_owner_session_probe_rule() {
    let result = owner_session_probe_required(false, 0);
    assert(result); // checks owner_session_probe_rule with check_owner_session_probe_rule in pause_cases::owner_session_probe_rule
}
}
