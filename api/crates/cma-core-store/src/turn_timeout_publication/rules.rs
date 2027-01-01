//! Parent and command selection for retained turn-timeout publication.

use cma_kit_mongo::transactions::CommitResolution;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures turn_timeout_parent_rule(expected_owner, parent_owner, status, result)))]
pub fn parent_allows(expected_owner: &str, parent_owner: &str, status: &str) -> bool {
    expected_owner == parent_owner && status != "retiring" && status != "retired"
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ParentFence<'a> {
    pub id: &'a str,
    pub revision: i64,
    pub counter: &'static str,
    pub increment: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures turn_timeout_fence_rule(id, revision, result)))]
pub fn parent_fence(id: &str, revision: i64) -> ParentFence<'_> {
    ParentFence {
        id,
        revision,
        counter: "turn_policy_parent_fence",
        increment: 1,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CompetingCommands<'a> {
    pub agent: &'a str,
    pub command: &'a str,
    pub statuses: [&'static str; 3],
    pub kind_field: &'static str,
    pub excluded_kind: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures turn_timeout_competing_rule(agent, command, result)))]
pub fn competing_commands<'a>(agent: &'a str, command: &'a str) -> CompetingCommands<'a> {
    CompetingCommands {
        agent,
        command,
        statuses: ["queued", "in_progress", "waiting_action"],
        kind_field: "record.receipt.envelope.command.type",
        excluded_kind: "message",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiptFields<'a> {
    pub version: i32,
    pub action: &'a str,
    pub fingerprint: &'a str,
    pub agent: &'a str,
    pub sequence: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures turn_timeout_receipt_rule(action, fingerprint, agent, sequence, result)))]
pub fn receipt_fields<'a>(
    action: &'a str,
    fingerprint: &'a str,
    agent: &'a str,
    sequence: i64,
) -> ReceiptFields<'a> {
    ReceiptFields {
        version: 1,
        action,
        fingerprint,
        agent,
        sequence,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CommitAction<E> {
    Published,
    CheckReceipt,
    Conflict,
    Failed(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures turn_timeout_commit_rule(resolution, result)))]
pub fn commit_action<E>(resolution: CommitResolution<E>) -> CommitAction<E> {
    match resolution {
        CommitResolution::Committed => CommitAction::Published,
        CommitResolution::Unknown(_) => CommitAction::CheckReceipt,
        CommitResolution::Retry(_) => CommitAction::Conflict,
        CommitResolution::Failed(error) => CommitAction::Failed(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConfirmationFailure<E> {
    Unconfirmed(&'static str),
    Read(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures turn_timeout_confirmation_rule(observed, result)))]
pub fn confirm_commit<E>(observed: Result<bool, E>) -> Result<(), ConfirmationFailure<E>> {
    match observed {
        Ok(true) => Ok(()),
        Ok(false) => Err(ConfirmationFailure::Unconfirmed(
            "turn policy commit outcome unconfirmed",
        )),
        Err(error) => Err(ConfirmationFailure::Read(error)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RECEIPT_FIELD: &str = "turn_policy_publication";

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures turn_timeout_command_open_rule(receipt, history_seal, result)))]
pub fn command_open(receipt: bool, history_seal: bool) -> bool {
    !receipt && !history_seal
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiptWrite<'a> {
    pub command: &'a str,
    pub revision: i64,
    pub receipt_field: &'static str,
    pub exists: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures turn_timeout_receipt_write_rule(command, revision, result)))]
pub fn receipt_write(command: &str, revision: i64) -> ReceiptWrite<'_> {
    ReceiptWrite {
        command,
        revision,
        receipt_field: RECEIPT_FIELD,
        exists: false,
    }
}

/// The command settles only while its stored record is the one of the proof and no settlement marker exists.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires equal.requires((stored, expected)) && single_record_answer(equal, stored, expected),
    ensures turn_timeout_command_current_rule(stored, expected, equal, receipt, history_seal, result)
))]
pub fn command_current<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    stored: &'a T,
    expected: &'a T,
    equal: F,
    receipt: bool,
    history_seal: bool,
) -> bool {
    equal(stored, expected) && command_open(receipt, history_seal)
}

/// A retained receipt confirms the settlement only when it is the expected one and its command has failed.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires receipt ==> status.requires(()) && single_status_answer(status),
    ensures turn_timeout_receipt_confirmed_rule(receipt, status, result)
))]
pub fn receipt_confirmed<
    S: FnOnce() -> Option<cma_conversation_types::sandbox::agent_io::AgentResponseStatus>,
>(
    receipt: bool,
    status: S,
) -> bool {
    receipt
        && matches!(
            status(),
            Some(cma_conversation_types::sandbox::agent_io::AgentResponseStatus::Failed)
        )
}
