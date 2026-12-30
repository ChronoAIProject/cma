use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus};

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

/// The runnable, failed or refused outcome of a parked wake after Revive.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PublishedWake {
    Runnable,
    AgentUnavailable,
    Refused,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_published_wake_result(status, result)))]
pub fn revive_published_wake(status: AgentStatus) -> PublishedWake {
    match status {
        AgentStatus::Ready | AgentStatus::Starting => PublishedWake::Runnable,
        AgentStatus::Failed => PublishedWake::AgentUnavailable,
        _ => PublishedWake::Refused,
    }
}

/// The stored command identity and ledger position of one response.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CancelledWake<'a> {
    pub command: &'a str,
    pub revision: u64,
    pub order: u64,
}

/// A cancellation must name this command, advance its preceding revision once
/// and have a later order than the cancelled command.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures revive_cancellation_receipt_result(wake, command, revision, order, accepted)))]
pub fn revive_cancellation_receipt_matches(
    wake: CancelledWake<'_>,
    command: &str,
    revision: u64,
    order: u64,
) -> bool {
    wake.command == command && revision.checked_add(1) == Some(wake.revision) && order > wake.order
}

/// The Revive identity and command cursor retained when a control interrupts a parked wake.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReviveWakeInterruption<'a> {
    pub sandbox: &'a str,
    pub operation: &'a str,
    pub origin_fence: u64,
    pub prior_revision: u64,
    pub control: &'a str,
    pub kind: MajorOpKind,
    pub fence: u64,
    pub cutoff: u64,
}

/// The current rollback may reuse only a control receipt that already
/// cancelled this exact command in the same original Revive operation.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures revive_interruption_result(receipt, sandbox, operation, origin, revision, cursor, accepted),
))]
pub fn revive_interruption_matches(
    receipt: ReviveWakeInterruption<'_>,
    sandbox: &str,
    operation: &str,
    origin: u64,
    revision: u64,
    cursor: u64,
) -> bool {
    receipt.sandbox == sandbox
        && receipt.operation == operation
        && receipt.origin_fence == origin
        && receipt.prior_revision.checked_add(1) == Some(revision)
        && !receipt.control.is_empty()
        && matches!(
            receipt.kind,
            MajorOpKind::StopAgent | MajorOpKind::DeleteAgent
        )
        && receipt.fence > 0
        && receipt.cutoff >= cursor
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

#[cfg(test)]
#[test]
fn revive_command_settlement_respects_agent_status_and_exact_cancellation() {
    assert_eq!(
        revive_published_wake(AgentStatus::Ready),
        PublishedWake::Runnable
    );
    assert_eq!(
        revive_published_wake(AgentStatus::Starting),
        PublishedWake::Runnable
    );
    assert_eq!(
        revive_published_wake(AgentStatus::Failed),
        PublishedWake::AgentUnavailable
    );
    assert_eq!(
        revive_published_wake(AgentStatus::Paused),
        PublishedWake::Refused
    );

    let wake = CancelledWake {
        command: "wake",
        revision: 3,
        order: 2,
    };
    assert!(revive_cancellation_receipt_matches(wake, "wake", 2, 3));
    assert!(!revive_cancellation_receipt_matches(wake, "other", 2, 3));
    assert!(!revive_cancellation_receipt_matches(wake, "wake", 1, 3));
    assert!(!revive_cancellation_receipt_matches(wake, "wake", 2, 2));
    assert!(!revive_cancellation_receipt_matches(
        wake,
        "wake",
        u64::MAX,
        3
    ));
}

#[cfg(test)]
#[test]
fn revive_interruption_keeps_only_the_exact_control_and_origin() {
    let stopped = ReviveWakeInterruption {
        sandbox: "sandbox",
        operation: "revive",
        origin_fence: 4,
        prior_revision: 11,
        control: "stop",
        kind: MajorOpKind::StopAgent,
        fence: 6,
        cutoff: 12,
    };
    assert!(revive_interruption_matches(
        stopped, "sandbox", "revive", 4, 12, 12
    ));
    assert!(!revive_interruption_matches(
        stopped, "sandbox", "revive", 5, 12, 12
    ));
    assert!(!revive_interruption_matches(
        stopped, "sandbox", "revive", 4, 12, 13
    ));
    let forged = ReviveWakeInterruption {
        kind: MajorOpKind::StartAgent,
        ..stopped
    };
    assert!(!revive_interruption_matches(
        forged, "sandbox", "revive", 4, 12, 12
    ));
}
