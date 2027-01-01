//! What a worker records after one attempt, from the record that it read back.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("settle_rules_spec.rs");

use super::waiting_rules::{claimable, queue_ended, Waiting, WorkKind};
#[cfg(verus_keep_ghost)]
use super::waiting_rules::{claimable_rule, queue_ended_rule};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Attempt<Code> {
    Finished,
    Retry,
    RetryAttachment,
    Reject(Code),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Settlement<Code> {
    /// The record changed. Its next reader decides.
    Leave,
    Corrupt,
    TimedOut,
    Reject(Code),
    Retry,
}

// Rule — An attempt without a claim settles only the record that it started from. The end of the queue wins over its answer, a refusal keeps its code, and an unbound command cannot have finished.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures unclaimed_settlement_rule(unchanged, work, now, &attempt, &settled)))]
pub fn unclaimed_settlement<Code>(
    unchanged: bool,
    work: Waiting,
    now: Option<u64>,
    attempt: Attempt<Code>,
) -> Settlement<Code> {
    if !unchanged {
        return Settlement::Leave;
    }
    if queue_ended(work.deadline, now) {
        return Settlement::TimedOut;
    }
    match attempt {
        Attempt::Reject(code) => Settlement::Reject(code),
        Attempt::Finished => Settlement::Corrupt,
        Attempt::Retry | Attempt::RetryAttachment => Settlement::Retry,
    }
}

// Rule — A Stop whose lease ended with its queue is refused by its revision, and only by the worker that held this lease.
#[cfg_attr(verus_keep_ghost, verus_spec(refuses => ensures expired_stop_rule(work, now, same_claim, refuses)))]
pub fn expired_stop(work: Waiting, now: Option<u64>, same_claim: bool) -> bool {
    matches!(work.kind, WorkKind::Interrupt)
        && claimable(work, now)
        && queue_ended(work.deadline, now)
        && same_claim
}

// Rule — The holder of a claim keeps the code of a refusal. A retry ends the command when its queue has ended and frees the claim otherwise. An unbound command cannot have finished.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures claimed_settlement_rule(work, now, &attempt, &settled)))]
pub fn claimed_settlement<Code>(
    work: Waiting,
    now: Option<u64>,
    attempt: Attempt<Code>,
) -> Settlement<Code> {
    match attempt {
        Attempt::Finished => Settlement::Corrupt,
        Attempt::Reject(code) => Settlement::Reject(code),
        Attempt::Retry | Attempt::RetryAttachment => {
            if queue_ended(work.deadline, now) {
                Settlement::TimedOut
            } else {
                Settlement::Retry
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReleasePaces {
    pub control: u128,
    pub message: u128,
    pub least: u128,
}

// Rule — A released command is free at once. When it waits for an attachment, an ordinary message waits at least the least pause and another command waits the control pause.
#[cfg_attr(verus_keep_ghost, verus_spec(pause => ensures release_pause_rule(attachment, append, paces, pause)))]
pub fn release_pause(attachment: bool, append: bool, paces: ReleasePaces) -> u128 {
    if !attachment {
        0
    } else if !append {
        paces.control
    } else if paces.message < paces.least {
        paces.least
    } else {
        paces.message
    }
}
