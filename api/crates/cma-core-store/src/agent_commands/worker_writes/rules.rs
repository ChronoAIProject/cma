//! Claim selection, lease changes and write acknowledgments of the command worker.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// One claimable row of the queue, in the order in which it may be taken.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct QueuedRow {
    pub before_restart: bool,
    pub holds_messages: bool,
    pub message: bool,
    pub ready: bool,
}

// Rule — Take the first ready row admitted after the owner's restart. A row that holds the message order keeps back every message from its own place on.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures next_claimable_rule(rows@, result)))]
pub fn next_claimable(rows: &[QueuedRow]) -> Option<usize> {
    let mut held = false;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= rows.len(),
            held == message_order_held(rows@, index as int),
            forall |earlier: int| 0 <= earlier < index ==> kept_back(rows@, earlier),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let row = rows[index];
        if !row.before_restart {
            held = held || row.holds_messages;
            if !(held && row.message) && row.ready {
                return Some(index);
            }
        }
        index += 1;
    }
    None
}

/// The identity and stored revision of one command.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CommandPosition<'a> {
    pub id: &'a str,
    pub revision: u64,
}

// Rule — A claim for an observed command takes only that command at that revision. A claim without one takes the selected command.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observed_selection_rule(observed, selected, result)))]
pub fn selects_observed(
    observed: Option<CommandPosition<'_>>,
    selected: CommandPosition<'_>,
) -> bool {
    match observed {
        None => true,
        Some(observed) => observed.id == selected.id && observed.revision == selected.revision,
    }
}

// Rule — An inline claim takes only the unchanged Interrupt that its dispatcher observed, before its queue deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |left: &'a Command, right: &'a Command| #[trigger] same.requires((left, right)),
    ensures inline_interrupt_rule(current, observed, same, interrupt, expired, result),
))]
pub fn claims_observed_interrupt<'a, Command, Same: Fn(&'a Command, &'a Command) -> bool>(
    current: &'a Command,
    observed: &'a Command,
    same: Same,
    interrupt: bool,
    expired: bool,
) -> bool {
    same(current, observed) && interrupt && !expired
}

/// A change that the holder of a claim asks for. Instants are Unix seconds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ClaimChange<At> {
    Renew {
        expires_at: At,
        expiry: Option<u64>,
        retained: Option<u64>,
    },
    Release,
    Reject,
}

/// The lease that the command and its lane both hold after a change.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LeaseWrite<At> {
    Extend(At),
    Clear,
}

// Rule — A renewal extends the lease to its own expiry and is refused when that is earlier than the retained one. A release and a refusal clear the lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_write_rule(change, result)))]
pub fn lease_write<At>(change: ClaimChange<At>) -> Option<LeaseWrite<At>> {
    match change {
        ClaimChange::Renew {
            expires_at,
            expiry,
            retained,
        } => {
            let shortened = match (expiry, retained) {
                (Some(expiry), Some(retained)) => expiry < retained,
                (None, Some(_)) => true,
                (_, None) => false,
            };
            if shortened {
                None
            } else {
                Some(LeaseWrite::Extend(expires_at))
            }
        }
        ClaimChange::Release | ClaimChange::Reject => Some(LeaseWrite::Clear),
    }
}

/// The next step of a parent fence, or its answer.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParentFence {
    Write,
    Find,
    Held,
    Lost,
}

// Rule — Without an Agent no fence is needed. A fence that matched its parent holds. One that did not holds only when the parent itself is gone.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures parent_fence_rule(agent, matched, parent, result)))]
pub fn parent_fence(agent: bool, matched: Option<u64>, parent: Option<bool>) -> ParentFence {
    if !agent {
        return ParentFence::Held;
    }
    match (matched, parent) {
        (None, _) => ParentFence::Write,
        (Some(1), _) => ParentFence::Held,
        (Some(_), None) => ParentFence::Find,
        (Some(_), Some(present)) => {
            if present {
                ParentFence::Lost
            } else {
                ParentFence::Held
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BatchRefusal {
    Conflict,
    Corrupt,
}

// Rule — The command and its lane must each match exactly one row, and only then a missing audit row is corruption.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures interrupt_batch_rule(command, lane, audited, result)))]
pub fn interrupt_batch(
    command: Option<u64>,
    lane: Option<u64>,
    audited: bool,
) -> Result<(), BatchRefusal> {
    match (command, lane) {
        (Some(1), Some(1)) => {
            if audited {
                Ok(())
            } else {
                Err(BatchRefusal::Corrupt)
            }
        }
        _ => Err(BatchRefusal::Conflict),
    }
}
