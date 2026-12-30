use cma_sandbox_domain::pause::*;

#[test]
fn keep_alive_rule() {
    let result = InactivityPauseCause::PlatformSpendStop.honours_keep_alive();
    assert!(!result);
}

#[test]
fn inactivity_time_rule() {
    let result = inactivity_time_refusal(Some(120), Some(60), 60, 60, 3600);
    assert!(result == Some(QuietRefusal::RecentSandboxActivity));
}

#[test]
fn quiet_header_rule() {
    let result = quiet_header(true, false, 0, true);
    assert!(result == Some(QuietRefusal::InvalidRuntime));
}

#[test]
fn conversation_rule() {
    let too_long = "a".repeat(513);
    let result = complete_conversation(Some(&too_long), Some(1), 1);
    assert!(!result);
    let exact = "é".repeat(256);
    assert!(complete_conversation(Some(&exact), Some(1), 1));
    assert!(!complete_conversation(Some("\t\u{2003}"), Some(1), 1));
    assert!(!complete_conversation(Some("c"), Some(0), 1));
    assert!(!complete_conversation(Some("c"), Some(1), 0));
}

#[test]
fn quiet_agent_rule() {
    let result = quiet_agent(true, true, None, true, false, false, true, true);
    assert!(result == Some(QuietRefusal::PendingAgentWork));
}

#[test]
fn quiet_log_rule() {
    let result = quiet_log("agent", 1, None, 2, 1);
    assert!(result == Some(QuietRefusal::MissingLogEvidence));
}

#[test]
fn roster_entry_rule() {
    let result = roster_entry_valid("sandbox", "sandbox", false);
    assert!(!result);
}

#[test]
fn pause_store_rule() {
    let result = pause_store_eligible(false, 0, false, true);
    assert!(!result);
}

#[test]
fn keep_alive_policy_rule() {
    let result = keep_alive_policy(Some(true), true);
    assert!(result == KeepAlivePolicy::ExplicitKeepAlive);
}

#[test]
fn agentless_child_rule() {
    let result = agentless_child(
        "sandbox",
        "owner",
        "sandbox",
        "owner",
        false,
        true,
        false,
        Some(1),
        false,
    );
    assert!(result == AgentlessChild::PendingWork);
}

#[test]
fn activity_age_rule() {
    let result = activity_old_enough(120, 60, 60);
    assert!(!result);
}

#[test]
fn pause_policy_rule() {
    let result = pause_policy_refusal(
        Some(4),
        5,
        true,
        true,
        60,
        60,
        None,
        None,
        InactivityPauseCause::Inactivity,
    );
    assert!(result == Some(PolicyRefusal::Changed));
}

#[test]
fn policy_revision_grace_and_spend_cause_have_precise_refusals() {
    use InactivityPauseCause::*;
    assert_eq!(
        pause_policy_refusal(
            Some(4),
            4,
            true,
            true,
            60,
            60,
            Some(119),
            Some(60),
            Inactivity
        ),
        Some(PolicyRefusal::Grace)
    );
    assert_eq!(
        pause_policy_refusal(
            Some(4),
            4,
            true,
            true,
            60,
            60,
            Some(120),
            Some(60),
            Inactivity
        ),
        None
    );
    assert_eq!(
        pause_policy_refusal(
            Some(4),
            4,
            true,
            true,
            60,
            60,
            None,
            Some(60),
            OperatorInactivity
        ),
        Some(PolicyRefusal::InvalidTime)
    );
    assert_eq!(
        pause_policy_refusal(
            Some(4),
            4,
            true,
            true,
            60,
            60,
            Some(119),
            Some(60),
            OperatorInactivity
        ),
        None
    );
    assert!(!PlatformSpendStop.honours_keep_alive());
    assert!(OperatorInactivity.honours_keep_alive());
    assert!(Inactivity.honours_keep_alive());
}

#[test]
fn agentless_workspace_rule() {
    let result = agentless_workspace("s", "o", "s", "o", true, WorkspaceSettlement::Removed(None));
    assert!(result == AgentlessWorkspace::MissingTime);
}

#[test]
fn owner_session_probe_rule() {
    let result = owner_session_probe_required(false, 0);
    assert!(result);
}

#[test]
fn workspace_quiet_proof_requires_scoped_settled_child_and_time() {
    use AgentlessWorkspace::{InvalidIdentity, MissingTime, PendingWork, Settled};
    use WorkspaceSettlement::{Pending, Ready, Removed};
    assert_eq!(
        agentless_workspace("s", "o", "other", "o", false, Pending),
        InvalidIdentity
    );
    assert_eq!(
        agentless_workspace("s", "o", "s", "other", true, Ready(Some("ready"))),
        InvalidIdentity
    );
    assert_eq!(
        agentless_workspace("s", "o", "s", "o", false, Ready(Some("ready"))),
        PendingWork
    );
    assert_eq!(
        agentless_workspace("s", "o", "s", "o", true, Pending),
        PendingWork
    );
    assert_eq!(
        agentless_workspace("s", "o", "s", "o", true, Ready(None)),
        MissingTime
    );
    assert_eq!(
        agentless_workspace("s", "o", "s", "o", true, Ready(Some("ready"))),
        Settled("ready")
    );
    assert_eq!(
        agentless_workspace("s", "o", "s", "o", true, Removed(Some("removed"))),
        Settled("removed")
    );
}

#[test]
fn owner_session_check_is_required_without_live_agents_or_strict_evidence() {
    assert!(owner_session_probe_required(false, 0));
    assert!(!owner_session_probe_required(false, 1));
    assert!(!owner_session_probe_required(true, 0));
    assert!(!owner_session_probe_required(true, 1));
}
