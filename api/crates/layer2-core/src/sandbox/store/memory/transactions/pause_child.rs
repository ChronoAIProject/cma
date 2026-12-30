use cma_sandbox_domain::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pause_child_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PauseChild {
    Preserve,
    Park,
    ForeignOwner,
    ActiveTurn,
}

/// Keep Startup and previously Paused Agents in place, but refuse unsettled turn custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_child_result(status, agent_owner, sandbox_owner, turn, timeout_present, result)))]
pub fn pause_child(
    status: AgentStatus,
    agent_owner: &str,
    sandbox_owner: &str,
    turn: Option<u64>,
    timeout_present: bool,
) -> PauseChild {
    use AgentStatus::*;

    if !matches!(
        status,
        Starting | Ready | Working | WaitingApproval | Paused
    ) {
        return PauseChild::Preserve;
    }
    if agent_owner != sandbox_owner {
        return PauseChild::ForeignOwner;
    }
    match status {
        Starting | Paused => {
            if turn.is_some() || timeout_present {
                PauseChild::ActiveTurn
            } else {
                PauseChild::Preserve
            }
        }
        _ => PauseChild::Park,
    }
}

#[cfg(test)]
#[test]
fn pause_child_preserves_startup_and_preparked_agents_and_refuses_inexact_ownership() {
    use AgentStatus::*;

    assert_eq!(pause_child(Ready, "a", "a", None, false), PauseChild::Park);
    assert_eq!(
        pause_child(Working, "a", "a", Some(7), true),
        PauseChild::Park
    );
    assert_eq!(
        pause_child(Starting, "a", "a", None, false),
        PauseChild::Preserve
    );
    assert_eq!(
        pause_child(Paused, "a", "a", None, false),
        PauseChild::Preserve
    );
    assert_eq!(
        pause_child(Paused, "a", "a", None, true),
        PauseChild::ActiveTurn
    );
    assert_eq!(
        pause_child(Starting, "a", "b", Some(7), true),
        PauseChild::ForeignOwner
    );
    assert_eq!(
        pause_child(Stopped, "a", "b", Some(7), true),
        PauseChild::Preserve
    );
}
