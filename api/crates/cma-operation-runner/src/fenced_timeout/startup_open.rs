//! Interpret the Open result before the fenced startup driver continues.

use super::{Outcome, PhaseBError};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_open_spec.rs");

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
