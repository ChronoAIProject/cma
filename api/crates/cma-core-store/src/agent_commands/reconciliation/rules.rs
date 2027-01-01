//! Which sent command is folded, what blocks it, and what its fold writes.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use super::super::legacy_evidence::rules::LogFailure;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What the stored row says about a command before its evidence is read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StoredCommand {
    pub sent: bool,
    pub ended: bool,
    pub blocked: bool,
    pub unchecked: bool,
}

// Rule — Only a sent command that has not ended is folded. A blocked one waits, except when its target was reported lost by a build that never checked the whole fold.
#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures open_command_rule(row, open)))]
pub fn command_is_open(row: StoredCommand) -> bool {
    row.sent && !row.ended && (!row.blocked || row.unchecked)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReadRefusal {
    Conflict,
    Corrupt,
    Unavailable,
}

// Rule — A gap and a conflict ask for another attempt, damage stays damage, and every other refusal is unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures read_refusal_rule(failure, refusal)))]
pub fn read_refusal(failure: LogFailure) -> ReadRefusal {
    match failure {
        LogFailure::Gap | LogFailure::Conflict => ReadRefusal::Conflict,
        LogFailure::Corrupt => ReadRefusal::Corrupt,
        LogFailure::Capacity | LogFailure::NotFound | LogFailure::Other => ReadRefusal::Unavailable,
    }
}

// Rule — A damaged record blocks the command, and for a Stop a conflicting one does too. Every other refusal is returned as it is.
#[cfg_attr(verus_keep_ghost, verus_spec(blocks => ensures blocking_refusal_rule(refusal, stop, blocks)))]
pub fn refusal_blocks(refusal: ReadRefusal, stop: bool) -> bool {
    match refusal {
        ReadRefusal::Corrupt => true,
        ReadRefusal::Conflict => stop,
        ReadRefusal::Unavailable => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LaneDamage {
    Counters,
    Record,
}

// Rule — A damaged lane is reported by its counters when these are invalid, and as unreadable otherwise.
#[cfg_attr(verus_keep_ghost, verus_spec(damage => ensures lane_damage_rule(invalid_counters, damage)))]
pub fn lane_damage(invalid_counters: bool) -> LaneDamage {
    if invalid_counters {
        LaneDamage::Counters
    } else {
        LaneDamage::Record
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RetryProof {
    Without,
    MissingOwner,
    Read,
}

// Rule — Only a deferred start asks whether its conversation may still retry. Where Agents are owned, that needs the owner of this execution first.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures retry_proof_rule(deferred, owned, has_owner, step)))]
pub fn retry_proof_step(deferred: bool, owned: bool, has_owner: bool) -> RetryProof {
    if !deferred {
        RetryProof::Without
    } else if owned && !has_owner {
        RetryProof::MissingOwner
    } else {
        RetryProof::Read
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommandFold {
    EndedStop,
    PendingStop,
    Command,
}

// Rule — A Stop whose turn ended without it is settled from that end. Any other Stop stays pending, and every other command is folded in the ordinary way.
#[cfg_attr(verus_keep_ghost, verus_spec(fold => ensures command_fold_rule(stop, missed_end, fold)))]
pub fn command_fold(stop: bool, missed_end: bool) -> CommandFold {
    if !stop {
        CommandFold::Command
    } else if missed_end {
        CommandFold::EndedStop
    } else {
        CommandFold::PendingStop
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FoldReason {
    Continuation,
    Evidence,
    Fold,
}

// Rule — A refused fold names the deferred start first. An older log counts as unreadable evidence unless the lost target was recorded before, and everything else is an invalid fold.
#[cfg_attr(verus_keep_ghost, verus_spec(reason => ensures fold_reason_rule(deferred, legacy, recorded_loss, reason)))]
pub fn fold_reason(deferred: bool, legacy: bool, recorded_loss: bool) -> FoldReason {
    if deferred {
        FoldReason::Continuation
    } else if legacy && !recorded_loss {
        FoldReason::Evidence
    } else {
        FoldReason::Fold
    }
}

// Rule — A failure is final when the command failed before its write started or with its runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(is_final => ensures final_failure_rule(failed, never_written, runtime_lost, is_final)))]
pub fn failure_is_final(failed: bool, never_written: bool, runtime_lost: bool) -> bool {
    failed && (never_written || runtime_lost)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StopStep {
    Continue,
    CheckTarget,
    ConfirmCheck,
    KeepLoss,
}

// Rule — A final failure is written whatever happened to the target. Otherwise a recorded loss is confirmed once when it was never checked and kept when it was, and any other Stop must still hold its target.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures stop_step_rule(final_failure, stop, recorded_loss, unchecked, step)))]
pub fn stop_step(
    final_failure: bool,
    stop: bool,
    recorded_loss: bool,
    unchecked: bool,
) -> StopStep {
    if final_failure {
        StopStep::Continue
    } else if recorded_loss {
        if unchecked {
            StopStep::ConfirmCheck
        } else {
            StopStep::KeepLoss
        }
    } else if stop {
        StopStep::CheckTarget
    } else {
        StopStep::Continue
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FoldFence {
    Without,
    Command,
    DeferredStart,
}

// Rule — A deferred start fences its Agent and its conversation even when the command did not change. Any other command holds its parent only when it is written.
#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures fold_fence_rule(deferred, changed, fence)))]
pub fn fold_fence(deferred: bool, changed: bool) -> FoldFence {
    if deferred {
        FoldFence::DeferredStart
    } else if changed {
        FoldFence::Command
    } else {
        FoldFence::Without
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FoldWrite {
    Without,
    Command,
    CommandAndLane,
}

// Rule — Only a changed command is written, and its lane only when the fold changed the lane.
#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures fold_write_rule(changed, same_lane, write)))]
pub fn fold_write(changed: bool, same_lane: bool) -> FoldWrite {
    if !changed {
        FoldWrite::Without
    } else if same_lane {
        FoldWrite::Command
    } else {
        FoldWrite::CommandAndLane
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FoldResult {
    Unchanged,
    Advanced,
    Settled,
}

// Rule — A changed command is settled when it ended and advanced otherwise.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fold_result_rule(changed, ended, result)))]
pub fn fold_result(changed: bool, ended: bool) -> FoldResult {
    if !changed {
        FoldResult::Unchanged
    } else if ended {
        FoldResult::Settled
    } else {
        FoldResult::Advanced
    }
}

// Rule — Only a first message that is open and bound to a command is settled, and after a publication only when that publication failed it.
#[cfg_attr(verus_keep_ghost, verus_spec(awaits => ensures awaiting_first_message_rule(published_failure, ended, bound, awaits)))]
pub fn first_message_awaits(
    published_failure: Option<bool>,
    ended: Option<bool>,
    bound: bool,
) -> bool {
    let published = match published_failure {
        Some(failed) => failed,
        None => true,
    };
    let open = match ended {
        Some(ended) => !ended,
        None => false,
    };
    published && open && bound
}

// Rule — The command of a first message must have been sent to the turn that the message names, or to none when it names none.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures kept_turn_rule(sent, turn, kept)))]
pub fn turn_is_kept(sent: Option<u64>, turn: Option<u64>) -> bool {
    match (sent, turn) {
        (Some(sent), Some(turn)) => sent == turn,
        (None, None) => true,
        _ => false,
    }
}

/// How the command of a first message ended.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct EndedMessage {
    pub kept_turn: bool,
    pub cancelled: bool,
    pub failed: bool,
    pub has_failure: bool,
    pub runtime_lost: bool,
}

// Rule — A first message was interrupted when its command kept the turn and was cancelled without a failure or failed with its runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(interrupted => ensures interrupted_first_message_rule(message, interrupted)))]
pub fn message_was_interrupted(message: EndedMessage) -> bool {
    message.kept_turn
        && ((message.cancelled && !message.has_failure) || (message.failed && message.runtime_lost))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EndedEvidence {
    Accept,
    Read,
    Conflict,
}

// Rule — A command that this transaction settled is accepted. One that had ended before must match its evidence again.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures ended_evidence_rule(settled, same_end, step)))]
pub fn ended_evidence(settled: bool, same_end: Option<bool>) -> EndedEvidence {
    if settled {
        return EndedEvidence::Accept;
    }
    match same_end {
        None => EndedEvidence::Read,
        Some(true) => EndedEvidence::Accept,
        Some(false) => EndedEvidence::Conflict,
    }
}
