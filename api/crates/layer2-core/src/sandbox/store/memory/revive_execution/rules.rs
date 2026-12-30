use cma_sandbox_domain::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The recorded allocation must belong to the current Revive and its admitted generation.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures revive_reservation_result(operation, generation, reservation, accepted)))]
pub fn revive_reservation_matches(
    operation: &str,
    generation: u64,
    reservation: Option<(&str, u64)>,
) -> bool {
    match reservation {
        Some((recorded, reserved)) => recorded == operation && reserved == generation,
        None => false,
    }
}

/// One Agent read from the Sandbox roster in Agent ID order.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RollbackAgent<'a> {
    pub status: AgentStatus,
    pub owner: &'a str,
    pub active_turn: Option<u64>,
    pub has_turn_timeout: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RollbackRoster {
    Eligible,
    Active,
    ForeignPaused(usize),
    TooManyPaused(usize),
}

/// An active Agent blocks settlement. Otherwise, check paused rows in
/// order and refuse at the first excess row or wrong owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_roster_result(owner, agents, limit, result)))]
pub fn revive_rollback_roster(
    owner: &str,
    agents: &[RollbackAgent<'_>],
    limit: usize,
) -> RollbackRoster {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= agents.len(),
            forall |i: int| 0 <= i < index ==> !blocks_revive_rollback(#[trigger] agents@[i]),
        decreases agents.len() - index,
    ))]
    while index < agents.len() {
        let agent = &agents[index];
        if matches!(
            agent.status,
            AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval
        ) || (matches!(agent.status, AgentStatus::Starting)
            && (agent.active_turn.is_some() || agent.has_turn_timeout))
        {
            return RollbackRoster::Active;
        }
        index += 1;
    }

    let mut index = 0;
    let mut paused = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= agents.len(), paused <= index,
            paused == paused_prefix(agents@, index as nat),
            forall |i: int| 0 <= i < agents.len() ==> !blocks_revive_rollback(#[trigger] agents@[i]),
            forall |i: int| 0 <= i < index ==> paused_row_allowed(owner, agents@, limit, i),
        decreases agents.len() - index,
    ))]
    while index < agents.len() {
        let agent = &agents[index];
        if matches!(agent.status, AgentStatus::Paused) {
            if paused >= limit {
                return RollbackRoster::TooManyPaused(index);
            }
            if agent.owner != owner {
                return RollbackRoster::ForeignPaused(index);
            }
            paused += 1;
        }
        index += 1;
    }
    RollbackRoster::Eligible
}

#[cfg(test)]
#[test]
fn revive_rollback_reservation_and_roster_require_exact_admission() {
    assert!(revive_reservation_matches(
        "revive-2",
        8,
        Some(("revive-2", 8))
    ));
    assert!(!revive_reservation_matches(
        "revive-2",
        8,
        Some(("revive-1", 8))
    ));
    assert!(!revive_reservation_matches(
        "revive-2",
        8,
        Some(("revive-2", 7))
    ));
    assert!(!revive_reservation_matches("revive-2", 8, None));

    let paused = RollbackAgent {
        status: AgentStatus::Paused,
        owner: "parent",
        active_turn: None,
        has_turn_timeout: false,
    };
    let foreign = RollbackAgent {
        owner: "foreign",
        ..paused
    };
    let starting = RollbackAgent {
        status: AgentStatus::Starting,
        ..paused
    };
    let timed = RollbackAgent {
        has_turn_timeout: true,
        ..starting
    };
    assert_eq!(
        revive_rollback_roster("parent", &[foreign, timed], 0),
        RollbackRoster::Active
    );
    assert_eq!(
        revive_rollback_roster("parent", &[starting, paused], 1),
        RollbackRoster::Eligible
    );
    assert_eq!(
        revive_rollback_roster("parent", &[paused, foreign], 1),
        RollbackRoster::TooManyPaused(1)
    );
    assert_eq!(
        revive_rollback_roster("parent", &[foreign, paused], 1),
        RollbackRoster::ForeignPaused(0)
    );
}
