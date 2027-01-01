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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PauseRosterEntry {
    OutsideParent,
    KeyMismatch,
    Include,
}

/// Include only this Sandbox's Agents, and check the actual map key before staging any writes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_roster_entry_rule(parent, row_parent, key, id, result)))]
pub fn pause_roster_entry(parent: &str, row_parent: &str, key: &str, id: &str) -> PauseRosterEntry {
    if row_parent != parent {
        PauseRosterEntry::OutsideParent
    } else if key != id {
        PauseRosterEntry::KeyMismatch
    } else {
        PauseRosterEntry::Include
    }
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

/// The facts read from one Agent and the row the admission will update.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PauseChildRecord<'a, R> {
    pub status: AgentStatus,
    pub owner: &'a str,
    pub turn: Option<u64>,
    pub timeout_present: bool,
    pub row: &'a R,
}

/// The decision and its exact input row at one position in the roster.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PauseChildStep<'a, R> {
    pub action: PauseChild,
    pub row: &'a R,
}

/// Keep every row's decision in order, including refusals, so the writer stops at the first failure.
#[cfg_attr(verus_keep_ghost, verus_spec(steps => ensures pause_child_plan_result(records@, owner, steps@)))]
pub fn pause_child_plan<'a, R>(
    records: &[PauseChildRecord<'a, R>],
    owner: &str,
) -> Vec<PauseChildStep<'a, R>> {
    let mut steps = Vec::with_capacity(records.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= records.len(), steps@.len() == index,
            forall |i: int| 0 <= i < index ==> pause_child_step_result(&records@[i], owner, #[trigger] steps@[i]),
        decreases records.len() - index,
    ))]
    while index < records.len() {
        let record = &records[index];
        steps.push(PauseChildStep {
            action: pause_child(
                record.status,
                record.owner,
                owner,
                record.turn,
                record.timeout_present,
            ),
            row: record.row,
        });
        index += 1;
    }
    steps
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

#[cfg(test)]
#[test]
fn pause_child_plan_keeps_every_row_and_refusal_in_input_order() {
    let records = [
        PauseChildRecord {
            status: AgentStatus::Ready,
            owner: "a",
            turn: None,
            timeout_present: false,
            row: &5,
        },
        PauseChildRecord {
            status: AgentStatus::Starting,
            owner: "b",
            turn: None,
            timeout_present: false,
            row: &8,
        },
        PauseChildRecord {
            status: AgentStatus::Paused,
            owner: "a",
            turn: None,
            timeout_present: false,
            row: &13,
        },
    ];
    let steps = pause_child_plan(&records, "a");
    assert_eq!(
        steps
            .into_iter()
            .map(|step| (*step.row, step.action))
            .collect::<Vec<_>>(),
        vec![
            (5, PauseChild::Park),
            (8, PauseChild::ForeignOwner),
            (13, PauseChild::Preserve),
        ]
    );
    assert!(pause_child_plan::<u8>(&[], "a").is_empty());
}
