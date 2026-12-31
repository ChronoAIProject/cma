//! Interpret the Open result before the fenced startup driver continues.

use super::{Outcome, PhaseBError, StartupOpenRoute};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_open_spec.rs");

/// Rule — A retained checkout refusal exposes its detail immediately after the exact Open refusal prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_checkout_detail_result(rejected, result)))]
pub fn startup_checkout_detail_offset(rejected: &[u8]) -> Option<usize> {
    let prefix: &[u8] = b"agent_worktree_checkout_retained: ";
    if rejected.len() < prefix.len() {
        return None;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= prefix.len() <= rejected.len(),
            prefix@ == b"agent_worktree_checkout_retained: "@,
            forall |i: int| 0 <= i < index ==> #[trigger] rejected@[i] == prefix@[i],
        decreases prefix.len() - index,
    ))]
    while index < prefix.len() {
        if rejected[index] != prefix[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(rejected@[index as int] != prefix@[index as int]);
            }
            return None;
        }
        index += 1;
    }
    Some(prefix.len())
}

/// An Open failure and any original evidence carried by the failure.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum StartupOpenFailure<Delay, Wake, Skill, Worktree, Write> {
    Effect(PhaseBError<Delay, Wake>),
    StartupHold,
    Worktree(Worktree),
    Skill(Skill),
    Write(Write),
    StaleFence,
    Superseded,
}

/// The payload to replay or the skill material available for a new payload.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupOpenPayload<Payload, Skills> {
    Replay(Payload),
    Build(Option<Skills>),
}

/// Rule — Replay the exact pinned Open payload if present. Otherwise build from the retained skill material or resolve it when absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_open_payload_result(pinned_payload, retained_skills, result)))]
pub fn startup_open_payload<Payload, Skills>(
    pinned_payload: Option<Payload>,
    retained_skills: Option<Skills>,
) -> StartupOpenPayload<Payload, Skills> {
    match pinned_payload {
        Some(payload) => StartupOpenPayload::Replay(payload),
        None => StartupOpenPayload::Build(retained_skills),
    }
}

/// Use the direct reply or start inspection with the selected notice policy.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupOpenContinuation<Reply> {
    UseDirect(Reply),
    Inspect { poll_notice: bool },
}

/// Rule — Keep the exact direct reply if present. Otherwise inspect, polling for sign-in only on the notice route.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_open_continuation_result(route, direct_reply, result)))]
pub fn startup_open_continuation<Reply>(
    route: StartupOpenRoute,
    direct_reply: Option<Reply>,
) -> StartupOpenContinuation<Reply> {
    match direct_reply {
        Some(reply) => StartupOpenContinuation::UseDirect(reply),
        None => StartupOpenContinuation::Inspect {
            poll_notice: matches!(route, StartupOpenRoute::InspectWithNotice),
        },
    }
}

/// Keep the first Open reply until the hydration route has settled.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupOpenHydration<Reply> {
    Retry(Reply),
    Return(Reply),
}

/// Rule — Retry direct Open only after successful hydration. Preserve the original Open reply on either route.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_open_after_hydration_result(first_reply, hydrated, result)))]
pub fn startup_open_after_hydration<Reply, Error>(
    first_reply: Reply,
    hydrated: Result<(), Error>,
) -> StartupOpenHydration<Reply> {
    match hydrated {
        Ok(()) => StartupOpenHydration::Retry(first_reply),
        Err(_) => StartupOpenHydration::Return(first_reply),
    }
}

/// The result and any observation to apply before returning it to the driver.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupOpenAction<Ready, Delay, Wake, Skill, Worktree, Write> {
    Return(Result<Ready, PhaseBError<Delay, Wake>>),
    RecordHold,
    RecordWorktree(Worktree, PhaseBError<Delay, Wake>),
    RecordSkill(Skill, PhaseBError<Delay, Wake>),
    Stop(Result<Outcome, Write>, PhaseBError<Delay, Wake>),
}

/// Rule — Pass on the original Open receipt or timed error. Skill and Worktree failures record their evidence before fatal rollback. A hold schedules its own retry. Custody and write refusals stop with their exact result.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures startup_open_action_result(observed, action)))]
pub fn startup_open_action<Ready, Delay, Wake, Skill, Worktree, Write>(
    observed: Result<Ready, StartupOpenFailure<Delay, Wake, Skill, Worktree, Write>>,
) -> StartupOpenAction<Ready, Delay, Wake, Skill, Worktree, Write> {
    match observed {
        Ok(ready) => StartupOpenAction::Return(Ok(ready)),
        Err(StartupOpenFailure::Effect(error)) => StartupOpenAction::Return(Err(error)),
        Err(StartupOpenFailure::StartupHold) => StartupOpenAction::RecordHold,
        Err(StartupOpenFailure::Worktree(evidence)) => {
            StartupOpenAction::RecordWorktree(evidence, PhaseBError::Fatal)
        }
        Err(StartupOpenFailure::Skill(evidence)) => {
            StartupOpenAction::RecordSkill(evidence, PhaseBError::Fatal)
        }
        Err(StartupOpenFailure::Write(error)) => {
            StartupOpenAction::Stop(Err(error), PhaseBError::CustodyLost)
        }
        Err(StartupOpenFailure::StaleFence) => {
            StartupOpenAction::Stop(Ok(Outcome::StaleFence), PhaseBError::CustodyLost)
        }
        Err(StartupOpenFailure::Superseded) => {
            StartupOpenAction::Stop(Ok(Outcome::Superseded), PhaseBError::CustodyLost)
        }
    }
}
