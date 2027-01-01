//! When a running startup publishes the sign-in request of its Open, and when it published it before.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use crate::agent_log_segments::startup_failure::scope_answer::rules::ScopeAnswer;
use cma_operation_runner::fenced_timeout::Confirmed;

use super::super::evidence::rules::{NoticeNumber, NumbersRefusal, StoredNotice};

/// A field that every stored notice must have.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NoticeField {
    Operation,
    Revision,
    Prior,
}

/// What the row of a startup says about its notice.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NoticeReplay {
    /// This startup has published none.
    New,
    /// This startup has published this notice already.
    Replay,
    Conflict,
    Unreadable(NoticeField),
    TooLarge(NoticeNumber),
}

/// The notice of another operation is replaced. The own one must name the same Open and a
/// revision that the Agent has reached.
#[cfg_attr(verus_keep_ghost, verus_spec(replay =>
    ensures startup_notice_replay_rule(notice, operation, origin, payload, reached, replay),
))]
pub fn notice_replay(
    notice: Option<&StoredNotice<'_>>,
    operation: &str,
    origin: u64,
    payload: &str,
    reached: u64,
) -> NoticeReplay {
    let Some(notice) = notice else {
        return NoticeReplay::New;
    };
    let Some(stored) = notice.operation else {
        return NoticeReplay::Unreadable(NoticeField::Operation);
    };
    if stored != operation {
        return NoticeReplay::New;
    }
    if origin > i64::MAX as u64 {
        return NoticeReplay::TooLarge(NoticeNumber::Origin(origin));
    }
    let Some(revision) = notice.revision else {
        return NoticeReplay::Unreadable(NoticeField::Revision);
    };
    let Some(prior) = notice.prior else {
        return NoticeReplay::Unreadable(NoticeField::Prior);
    };
    let same = notice.origin == Some(origin as i64)
        && matches!(notice.payload, Some(stored) if stored == payload)
        && prior < i64::MAX
        && prior + 1 == revision
        && revision >= 0
        && revision as u64 <= reached;
    if same {
        NoticeReplay::Replay
    } else {
        NoticeReplay::Conflict
    }
}

/// How a repeated notice goes on.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReplayStep {
    ReadLog,
    Replayed,
    Conflict,
}

/// A repeated notice stands while the Sandbox still waits for the sign-in and the log has its row.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures startup_replay_step_rule(required, recorded, step),
))]
pub fn replay_step(required: bool, recorded: Option<bool>) -> ReplayStep {
    match recorded {
        _ if !required => ReplayStep::Conflict,
        None => ReplayStep::ReadLog,
        Some(true) => ReplayStep::Replayed,
        Some(false) => ReplayStep::Conflict,
    }
}

/// Another use of a Workspace may advance its revision. Everything else stays as it was claimed.
#[cfg_attr(verus_keep_ghost, verus_spec(follows =>
    requires crate::rules::answers_one_result(same_otherwise),
    ensures startup_notice_workspace_rule(held, claimed, same_otherwise, follows),
))]
pub fn workspace_follows(held: u64, claimed: u64, same_otherwise: impl FnOnce() -> bool) -> bool {
    held >= claimed && same_otherwise()
}

/// The stored Agent beside the claimed one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentSince {
    Claimed,
    /// Its owner may have changed it since the claim.
    Later,
    Other,
}

/// Only a later revision can hold a change of the owner.
#[cfg_attr(verus_keep_ghost, verus_spec(since =>
    ensures startup_agent_since_rule(same, claimed, stored, since),
))]
pub fn agent_since(same: bool, claimed: u64, stored: u64) -> AgentSince {
    if same {
        AgentSince::Claimed
    } else if stored > claimed {
        AgentSince::Later
    } else {
        AgentSince::Other
    }
}

/// The first message that came after the claim.
#[cfg_attr(verus_keep_ghost, verus_spec(new =>
    ensures startup_new_message_rule(claimed, stored, new),
))]
pub fn new_first_message<'a, M>(claimed: Option<&M>, stored: Option<&'a M>) -> Option<&'a M> {
    match claimed {
        Some(_) => None,
        None => stored,
    }
}

/// A new first message with its command. The claim itself must have had none.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct NewMessage {
    pub claimed_command: bool,
    pub claimed_hold: bool,
    pub bound: bool,
    pub pending: bool,
    pub queued: bool,
    pub attempt: u32,
    pub recovery: u32,
}

/// A first message may arrive during the Open only if nobody has delivered any of it.
#[cfg_attr(verus_keep_ghost, verus_spec(waits =>
    ensures startup_message_waits_rule(message, waits),
))]
pub fn new_message_waits(message: NewMessage) -> bool {
    !message.claimed_command
        && !message.claimed_hold
        && message.bound
        && message.pending
        && message.queued
        && message.attempt == 0
        && message.recovery == 0
}

/// The position of an Agent includes the row of its notice only if the notice names the next one.
#[cfg_attr(verus_keep_ghost, verus_spec(expected =>
    ensures startup_notice_head_rule(position, notice, expected),
))]
pub fn position_with_notice(
    position: u64,
    notice: Option<Option<i64>>,
) -> Result<u64, NumbersRefusal> {
    let Some(head) = notice else {
        return Ok(position);
    };
    if position == u64::MAX {
        return Err(NumbersRefusal::LastPosition);
    }
    let next = position + 1;
    if next > i64::MAX as u64 {
        return Err(NumbersRefusal::TooLarge(NoticeNumber::Position(next)));
    }
    if head == Some(next as i64) {
        Ok(next)
    } else {
        Ok(position)
    }
}

/// How the transaction of a notice ends.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NoticeEnd<E> {
    Commit(Confirmed<()>),
    /// Abort and start again.
    Again,
    Abort(Result<Confirmed<()>, E>),
}

/// A repeated notice is committed as well, because its read is what confirms it.
#[cfg_attr(verus_keep_ghost, verus_spec(end =>
    requires written matches Err(error) ==> crate::rules::answers_one_result_to(transient, &error),
    ensures startup_notice_end_rule(written, transient, end),
))]
pub fn notice_end<E>(
    written: Result<Confirmed<()>, E>,
    transient: impl FnOnce(&E) -> bool,
) -> NoticeEnd<E> {
    match written {
        Ok(Confirmed::Applied(done)) => NoticeEnd::Commit(Confirmed::Applied(done)),
        Ok(Confirmed::Replayed(done)) => NoticeEnd::Commit(Confirmed::Replayed(done)),
        Ok(refused) => NoticeEnd::Abort(Ok(refused)),
        Err(error) => {
            if transient(&error) {
                NoticeEnd::Again
            } else {
                NoticeEnd::Abort(Err(error))
            }
        }
    }
}

/// A committed notice counts only for an operation that is still current. An aborted commit has no
/// answer.
#[cfg_attr(verus_keep_ghost, verus_spec(answer =>
    ensures startup_notice_answer_rule(committed, confirmed, answer),
))]
pub fn notice_answer(
    committed: bool,
    confirmed: Confirmed<()>,
) -> ScopeAnswer<Option<Confirmed<()>>> {
    if committed {
        ScopeAnswer::IfCurrent {
            current: Some(confirmed),
            lapsed: Some(Confirmed::Superseded),
        }
    } else {
        ScopeAnswer::Final(None)
    }
}
