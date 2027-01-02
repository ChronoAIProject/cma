//! Decide who may settle a stale turn, what its transaction locks and what confirms its receipt.

use crate::agent_log_codec::turn::LogEvent;
use crate::compared::rules::{same_values, Compared};
use crate::worktrees::rules::cas_matched_one;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The Agent ownership of this process beside the owner that observed the turn.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct SettlementOwner<'a> {
    pub coordinated: bool,
    /// What the authority of the running work said when it was asked. One with another token is not asked.
    pub live: Option<bool>,
    pub instance: Option<&'a str>,
    pub token_instance: &'a str,
}

// Rule — Only the instance that still owns the Agent settles its turn.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures settlement_owner_rule(owner, current)))]
pub fn settlement_owner_is_current(owner: SettlementOwner<'_>) -> bool {
    match (owner.live, owner.instance) {
        (Some(true), Some(instance)) => owner.coordinated && instance == owner.token_instance,
        _ => false,
    }
}

/// The stored response command of the turn.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SourceCommand<'a, D, E> {
    pub command: Compared<'a, D, D, E>,
    pub has_receipt: bool,
    pub is_sealed: bool,
}

// Rule — A turn is settled once, on the command that was observed, and never below a history seal.
#[cfg_attr(verus_keep_ghost, verus_spec(open =>
    requires one_answer(source.command),
    ensures settlement_source_rule(source, open),
))]
pub fn source_is_unsettled<'a, D, E: Fn(&'a D, &'a D) -> bool>(
    source: SourceCommand<'a, D, E>,
) -> bool {
    let SourceCommand {
        command,
        has_receipt,
        is_sealed,
    } = source;
    same_values(command) && !has_receipt && !is_sealed
}

/// Why the transaction ended before its commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ApplyFailure {
    Refused,
    Driver { transient: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ApplyAnswer {
    /// Return the refusal unchanged.
    Refusal,
    Conflict,
    Unavailable,
}

// Rule — A refusal stays as it is. A transient driver error is a conflict, every other one is unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures settlement_failure_rule(failure, answer)))]
pub fn apply_answer(failure: ApplyFailure) -> ApplyAnswer {
    match failure {
        ApplyFailure::Refused => ApplyAnswer::Refusal,
        ApplyFailure::Driver { transient: true } => ApplyAnswer::Conflict,
        ApplyFailure::Driver { transient: false } => ApplyAnswer::Unavailable,
    }
}

// Rule — The settled command moves on by one revision when the turn was interrupted.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures settlement_revision_rule(revision, interrupted, settled)))]
pub fn settled_revision(revision: u64, interrupted: bool) -> Option<u64> {
    if !interrupted {
        Some(revision)
    } else if revision < u64::MAX {
        Some(revision + 1)
    } else {
        None
    }
}

// Rule — An interrupted turn ends as interrupted, every other stale turn as failed. No other event ends it.
#[cfg_attr(verus_keep_ghost, verus_spec(ends => ensures settlement_terminal_rule(event, turn, interrupted, ends)))]
pub fn event_ends_turn(event: LogEvent, turn: u64, interrupted: bool) -> bool {
    match event {
        LogEvent::TurnFailed(ended) => !interrupted && ended == turn,
        LogEvent::TurnInterrupted(ended) => interrupted && ended == turn,
        _ => false,
    }
}

// Rule — The first event that ends the turn ends it, at whatever place it stands. Without such an event there is none.
#[cfg_attr(verus_keep_ghost, verus_spec(at => ensures settlement_end_rule(events, turn, interrupted, at)))]
pub fn turn_end_position(events: &[LogEvent], turn: u64, interrupted: bool) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= events.len(),
            forall |i: int| 0 <= i < index ==> settlement_terminal_rule(#[trigger] events@[i], turn, interrupted, false),
        decreases events.len() - index,
    ))]
    while index < events.len() {
        if event_ends_turn(events[index], turn, interrupted) {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// The receipt on the command beside the proof of this settlement.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StoredReceipt<'a> {
    pub version: u32,
    pub proof: &'a str,
    pub terminal: i64,
    pub budget_key: Option<&'a str>,
}

// Rule — A receipt belongs to one proof, one terminal event and the budget row of the same turn.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures settlement_receipt_rule(receipt, proof, terminal, key, same)))]
pub fn receipt_is_of_this_proof(
    receipt: StoredReceipt<'_>,
    proof: &str,
    terminal: u64,
    key: &str,
) -> bool {
    let same_budget = match receipt.budget_key {
        Some(recorded) => recorded == key,
        None => true,
    };
    receipt.version == 1
        && receipt.proof == proof
        && receipt.terminal >= 0
        && receipt.terminal as u64 == terminal
        && same_budget
}

/// The stored event at the sequence of the receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StoredEvent<'a, K, E> {
    pub agent: &'a str,
    pub sequence: u64,
    /// The whole kind with its payload, beside the one of the proof.
    pub kind: Compared<'a, K, K, E>,
    pub at: &'a str,
}

// Rule — A receipt counts only beside its own terminal event, at the time that the receipt names.
#[cfg_attr(verus_keep_ghost, verus_spec(confirms =>
    requires one_answer(event.kind),
    ensures settlement_stored_event_rule(event, agent, terminal, at, confirms),
))]
pub fn event_confirms_receipt<'a, K, E: Fn(&'a K, &'a K) -> bool>(
    event: StoredEvent<'a, K, E>,
    agent: &str,
    terminal: u64,
    at: &str,
) -> bool {
    event.agent == agent && event.sequence == terminal && event.at == at && same_values(event.kind)
}

/// What the receipt and the budget row say about the money of the turn.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BudgetEvidence<R> {
    /// The turn never reserved a budget.
    Unused,
    /// Check that this row is settled.
    Check(R),
    /// Only one of the two exists.
    Contradiction,
}

// Rule — A budget row and its key on the receipt exist together or not at all.
#[cfg_attr(verus_keep_ghost, verus_spec(evidence => ensures settlement_budget_rule(recorded, row, evidence)))]
pub fn budget_evidence<K, R>(recorded: Option<K>, row: Option<R>) -> BudgetEvidence<R> {
    match (recorded, row) {
        (Some(_), Some(row)) => BudgetEvidence::Check(row),
        (None, None) => BudgetEvidence::Unused,
        _ => BudgetEvidence::Contradiction,
    }
}

/// One condition on a stored row that the settlement changes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SettlementTerm {
    Id,
    Version,
    Revision,
    /// The row has no field of this name.
    Absent(&'static str),
}

// Rule — Every term reads the stored field that it names.
#[cfg_attr(verus_keep_ghost, verus_spec(path => ensures settlement_path_rule(term, path)))]
pub fn term_path(term: SettlementTerm) -> &'static str {
    match term {
        SettlementTerm::Id => "_id",
        SettlementTerm::Version => "document_schema_version",
        SettlementTerm::Revision => "revision",
        SettlementTerm::Absent(field) => field,
    }
}

// Rule — The Sandbox is fenced at the revision that was observed.
#[cfg_attr(verus_keep_ghost, verus_spec(terms => ensures settlement_parent_rule(terms)))]
pub fn parent_fence_terms() -> [SettlementTerm; 3] {
    [
        SettlementTerm::Id,
        SettlementTerm::Version,
        SettlementTerm::Revision,
    ]
}

// Rule — The command takes one receipt at its settled revision, and none below a history seal.
#[cfg_attr(verus_keep_ghost, verus_spec(terms => ensures settlement_command_rule(terms)))]
pub fn command_receipt_terms() -> [SettlementTerm; 4] {
    [
        SettlementTerm::Id,
        SettlementTerm::Revision,
        SettlementTerm::Absent("stale_turn_publication"),
        SettlementTerm::Absent("channel_history_seal"),
    ]
}

/// The next fact of the stale-turn transaction, after the preceding stage has succeeded.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum SettlementStep {
    ActiveTurn(Option<u64>),
    Terminal(bool),
    History(bool),
    SourceRow(bool),
    SourceUnsettled(bool),
    ParentRow(bool),
    ParentMatches(bool),
    ParentFence(u64),
    StopRequested(bool),
    StopRow(bool),
    StopMatches(bool),
    PendingControls(bool),
    AgentRow(bool),
    AgentMatches(bool),
    CheckpointMatches(bool),
    LastLogRow(bool),
    OriginalBudget(bool),
    Published(bool),
    SettledBudgetRow(bool),
    ReceiptRevision(Option<u64>),
    ReceiptWrite(u64),
}

/// What the transaction does with that fact before it can advance again.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum SettlementAction {
    LocateTerminal(u64),
    ReadHistory,
    Conflict,
    ReadSource,
    DecodeSource,
    ReadParent,
    DecodeParent,
    FenceParent,
    CheckStop,
    ReadStop,
    ReadControls,
    CheckStopIdentity,
    ReadAgent,
    DecodeAgent,
    CheckCheckpoint,
    ReadLastLog,
    ReadBudget,
    ValidateOriginalBudget,
    Publish,
    ReadSettledBudget,
    EncodeReceipt,
    ValidateSettledBudget,
    Complete,
    WriteReceipt(u64),
}

// Rule — Refuse the first missing or changed record, and advance only after the matching write at each fence.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures apply_stale_turn_rule(step, action)))]
pub fn apply_stale_turn(step: SettlementStep) -> SettlementAction {
    match step {
        SettlementStep::ActiveTurn(turn) => match turn {
            Some(turn) => SettlementAction::LocateTerminal(turn),
            None => SettlementAction::Conflict,
        },
        SettlementStep::Terminal(found) => {
            if found {
                SettlementAction::ReadHistory
            } else {
                SettlementAction::Conflict
            }
        }
        SettlementStep::History(found) => {
            if found {
                SettlementAction::ReadSource
            } else {
                SettlementAction::Conflict
            }
        }
        SettlementStep::SourceRow(found) => {
            if found {
                SettlementAction::DecodeSource
            } else {
                SettlementAction::Conflict
            }
        }
        SettlementStep::SourceUnsettled(found) => {
            if found {
                SettlementAction::ReadParent
            } else {
                SettlementAction::Conflict
            }
        }
        SettlementStep::ParentRow(found) => {
            if found {
                SettlementAction::DecodeParent
            } else {
                SettlementAction::Conflict
            }
        }
        SettlementStep::ParentMatches(found) => {
            if found {
                SettlementAction::FenceParent
            } else {
                SettlementAction::Conflict
            }
        }
        SettlementStep::ParentFence(matched) => {
            if cas_matched_one(matched) {
                SettlementAction::CheckStop
            } else {
                SettlementAction::Conflict
            }
        }
        SettlementStep::StopRequested(found) => {
            if found {
                SettlementAction::ReadStop
            } else {
                SettlementAction::ReadControls
            }
        }
        SettlementStep::StopRow(found) => {
            if found {
                SettlementAction::CheckStopIdentity
            } else {
                SettlementAction::Conflict
            }
        }
        SettlementStep::StopMatches(found) => {
            if found {
                SettlementAction::ReadControls
            } else {
                SettlementAction::Conflict
            }
        }
        SettlementStep::PendingControls(found) => {
            if found {
                SettlementAction::Conflict
            } else {
                SettlementAction::ReadAgent
            }
        }
        SettlementStep::AgentRow(found) => {
            if found {
                SettlementAction::DecodeAgent
            } else {
                SettlementAction::Conflict
            }
        }
        SettlementStep::AgentMatches(found) => {
            if found {
                SettlementAction::CheckCheckpoint
            } else {
                SettlementAction::Conflict
            }
        }
        SettlementStep::CheckpointMatches(found) => {
            if found {
                SettlementAction::ReadLastLog
            } else {
                SettlementAction::Conflict
            }
        }
        SettlementStep::LastLogRow(found) => {
            if found {
                SettlementAction::ReadBudget
            } else {
                SettlementAction::Conflict
            }
        }
        SettlementStep::OriginalBudget(found) => {
            if found {
                SettlementAction::ValidateOriginalBudget
            } else {
                SettlementAction::Publish
            }
        }
        SettlementStep::Published(found) => {
            if found {
                SettlementAction::ReadSettledBudget
            } else {
                SettlementAction::EncodeReceipt
            }
        }
        SettlementStep::SettledBudgetRow(found) => {
            if found {
                SettlementAction::ValidateSettledBudget
            } else {
                SettlementAction::Conflict
            }
        }
        SettlementStep::ReceiptRevision(revision) => match revision {
            Some(revision) => SettlementAction::WriteReceipt(revision),
            None => SettlementAction::Conflict,
        },
        SettlementStep::ReceiptWrite(matched) => {
            if cas_matched_one(matched) {
                SettlementAction::Complete
            } else {
                SettlementAction::Conflict
            }
        }
    }
}
