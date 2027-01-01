//! Decide whether a stored Restart, its recorded Open and its teardown request belong to one Agent.
use cma_sandbox_domain::status::AgentStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use crate::{
    agent_control_lineage::rules::stored_text,
    agent_control_receipt::rules::{receipt_subject_matches, ControlSubject},
    agent_restart_predecessor::rules::{AcceptedRestart, LaterRuntime},
};

/// The process effect that one entry of the work ledger names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessEffect {
    Open,
    Close,
    /// The entry names an effect outside the process.
    Other,
}

/// One receipt or one unresolved effect of the work ledger.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct LedgerEntry<'a> {
    pub effect: ProcessEffect,
    pub operation: &'a str,
    pub digest: &'a str,
}

/// The Open that a Restart recorded before it was sent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RecordedOpen<'a> {
    pub slot: &'a str,
    pub operation: &'a str,
    pub digest: &'a str,
    /// The incarnation that the operation ID names for this Agent.
    pub incarnation: Option<u64>,
    pub resume: Option<&'a str>,
}

/// Whether an older record still names the present runtime.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthorityStanding {
    Invalid,
    Stale,
    Current,
}

/// The stored request that ends a Restart.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct TeardownRequest<'a> {
    pub subject: ControlSubject<'a>,
    pub status: AgentStatus,
    pub expected: u64,
    pub revision: i64,
    /// The reason of a Stop. A Delete names none.
    pub reason: Option<&'a str>,
    pub restart: &'a str,
}

// Rule — A boot ID has 32 lowercase hexadecimal digits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures boot_id_rule(bytes@, result)))]
pub fn boot_id_valid(bytes: &[u8]) -> bool {
    if bytes.len() != 32 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(), bytes.len() == 32,
            forall |i: int| 0 <= i < index ==> boot_digit(bytes@[i]),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !matches!(byte, b'0'..=b'9' | b'a'..=b'f') {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — An older record is invalid without exactly a runtime of this Sandbox and its boot ID, and stale unless the retained runtime is the same.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_authority_rule(fields, runtime, sandbox, retained, result)))]
pub fn open_authority(
    fields: usize,
    runtime: Option<&LaterRuntime<'_>>,
    sandbox: &str,
    retained: Option<&LaterRuntime<'_>>,
) -> AuthorityStanding {
    let Some(runtime) = runtime else {
        return AuthorityStanding::Invalid;
    };
    if fields != 2 || runtime.sandbox != sandbox || !boot_id_valid(runtime.boot.as_bytes()) {
        return AuthorityStanding::Invalid;
    }
    let Some(retained) = retained else {
        return AuthorityStanding::Stale;
    };
    if retained.sandbox == sandbox
        && runtime.generation == retained.generation
        && runtime.home == retained.home
        && runtime.boot == retained.boot
    {
        AuthorityStanding::Current
    } else {
        AuthorityStanding::Stale
    }
}

// Rule — A recorded Open belongs to the slot of its Agent and still has its own digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires intact.requires(()),
        forall |yes: bool| !(#[trigger] intact.ensures((), yes) && intact.ensures((), !yes)),
    ensures open_recorded_rule(slot, agent, intact, result),
))]
pub fn open_recorded<F: FnOnce() -> bool>(slot: &str, agent: &str, intact: F) -> bool {
    slot == agent && intact()
}

// Rule — An Open continues a Restart only in the next incarnation, for the same Agent and conversation, and with its own digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires intact.requires(()),
        forall |yes: bool| !(#[trigger] intact.ensures((), yes) && intact.ensures((), !yes)),
    ensures open_continues_rule(agent, accepted, open, intact, result),
))]
pub fn open_continues<F: FnOnce() -> bool>(
    agent: &str,
    accepted: &AcceptedRestart<'_>,
    open: &RecordedOpen<'_>,
    intact: F,
) -> bool {
    let next = match open.incarnation {
        Some(incarnation) => incarnation == accepted.incarnation && incarnation > 1,
        None => false,
    };
    let resumed = match &accepted.origin {
        Some(origin) => stored_text(open.resume, origin.conversation),
        None => false,
    };
    next && resumed && open_recorded(open.slot, agent, intact)
}

// Rule — No receipt of the ledger names an effect of the process.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures process_untouched_rule(receipts@, result)))]
pub fn process_untouched(receipts: &[LedgerEntry<'_>]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= receipts.len(),
            forall |i: int| 0 <= i < index ==> receipts@[i].effect is Other,
        decreases receipts.len() - index
    ))]
    while index < receipts.len() {
        if !matches!(receipts[index].effect, ProcessEffect::Other) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A sent Restart has its Open as the only unresolved effect and no process receipt; before it is sent nothing is unresolved.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires intact.requires(()),
        forall |yes: bool| !(#[trigger] intact.ensures((), yes) && intact.ensures((), !yes)),
    ensures restart_ledger_rule(agent, accepted, open, debts@, receipts@, intact, result),
))]
pub fn restart_ledger<F: FnOnce() -> bool>(
    agent: &str,
    accepted: &AcceptedRestart<'_>,
    open: Option<&RecordedOpen<'_>>,
    debts: &[LedgerEntry<'_>],
    receipts: &[LedgerEntry<'_>],
    intact: F,
) -> bool {
    let Some(open) = open else {
        return debts.len() == 0;
    };
    debts.len() == 1
        && matches!(debts[0].effect, ProcessEffect::Open)
        && debts[0].operation == open.operation
        && debts[0].digest == open.digest
        && process_untouched(receipts)
        && open_continues(agent, accepted, open, intact)
}

// Rule — Restart work is read only for a restarting Agent that nobody asked to stop.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_running_rule(status, requested, result)))]
pub fn restart_running(status: AgentStatus, requested: Option<&str>) -> bool {
    matches!(status, AgentStatus::Restarting) && requested.is_none()
}

// Rule — A stored teardown is read only for a restarting Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures teardown_present_rule(status, stored, result)))]
pub fn teardown_present<V>(status: AgentStatus, stored: Option<V>) -> Option<V> {
    if matches!(status, AgentStatus::Restarting) {
        stored
    } else {
        None
    }
}

// Rule — A teardown belongs to this Restart only when it was asked of the restarting Agent after the acceptance, scheduled at the next revision, with the same consumed Stop and the same reason; a Delete stops for the owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires same_predecessor.requires(()),
        forall |yes: bool| !(#[trigger] same_predecessor.ensures((), yes) && same_predecessor.ensures((), !yes)),
    ensures teardown_requested_rule(request, agent, revision, reason, accepted, same_predecessor, result),
))]
pub fn teardown_requested<F: FnOnce() -> bool>(
    request: &TeardownRequest<'_>,
    agent: &ControlSubject<'_>,
    revision: u64,
    reason: Option<&str>,
    accepted: &AcceptedRestart<'_>,
    same_predecessor: F,
) -> bool {
    let asked = match request.reason {
        Some(reason) => reason,
        None => "owner",
    };
    receipt_subject_matches(&request.subject, agent, request.revision, revision)
        && matches!(request.status, AgentStatus::Restarting)
        && request.expected >= accepted.revision
        && request.revision > 0
        && request.revision as u64 - 1 == request.expected
        && stored_text(reason, asked)
        && request.restart == accepted.operation
        && same_predecessor()
}
