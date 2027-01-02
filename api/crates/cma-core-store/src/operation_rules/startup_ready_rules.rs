//! Choose the writes that publish a claimed StartAgent as Ready.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_ready_rules_spec.rs");

/// Result of the guarded prefix of a Ready write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadyWriteResult {
    Applied,
    StaleFence,
    Superseded,
}

/// The next effect or refusal from the ordered Ready transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadyPublicationStep<'a, Source, State> {
    ReadSource,
    ReturnSource(ReadyAnswer),
    BuildState(&'a Source),
    WriteReady(&'a State),
    EndSignIn(&'a State),
    Finish(&'a State),
    End(ReadyAnswer, bool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadyAnswer {
    Committed,
    Replayed,
    KnownAborted,
    Unresolved,
    StaleFence,
    Superseded,
}

/// Evidence collected in order within the existing Ready transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReadyPublication<'a, Source, State> {
    /// The source read can settle a replay or refuse before a write.
    pub source: Option<Result<&'a Source, ReadyAnswer>>,
    /// Absence after the build means the pinned Open request did not match.
    pub built: Option<Option<&'a State>>,
    pub written: Option<ReadyWriteResult>,
    pub signed_in: bool,
    pub finished: Option<ReadyAnswer>,
}

// Rule — Read the source, build the state, write Ready, end sign-in and finish, in that order. The first refusal ends the transaction. Only the committed finish asks for commit.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures startup_ready_publication_rule(facts, step)))]
pub fn startup_ready_publication_step<'a, Source, State>(
    facts: &ReadyPublication<'a, Source, State>,
) -> ReadyPublicationStep<'a, Source, State> {
    let source = match facts.source {
        None => return ReadyPublicationStep::ReadSource,
        Some(Err(answer)) => return ReadyPublicationStep::ReturnSource(answer),
        Some(Ok(source)) => source,
    };
    let state = match facts.built {
        None => return ReadyPublicationStep::BuildState(source),
        Some(None) => return ReadyPublicationStep::End(ReadyAnswer::Superseded, false),
        Some(Some(state)) => state,
    };
    match facts.written {
        None => return ReadyPublicationStep::WriteReady(state),
        Some(ReadyWriteResult::StaleFence) => {
            return ReadyPublicationStep::End(ReadyAnswer::StaleFence, false)
        }
        Some(ReadyWriteResult::Superseded) => {
            return ReadyPublicationStep::End(ReadyAnswer::Superseded, false)
        }
        Some(ReadyWriteResult::Applied) => {}
    }
    if !facts.signed_in {
        return ReadyPublicationStep::EndSignIn(state);
    }
    match facts.finished {
        None => ReadyPublicationStep::Finish(state),
        Some(answer) => ReadyPublicationStep::End(answer, matches!(answer, ReadyAnswer::Committed)),
    }
}

/// The end of a successful Ready write in its guarded transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinishStartupStep<'a, Command, Event> {
    AdvanceWorktree,
    AppendEvent,
    ReleaseFirstCommand(&'a Command),
    EndLease(&'a Event),
    Committed,
    Superseded,
}

/// The effects completed after writing Ready and ending sign-in.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct FinishStartup<'a, Command, Event> {
    pub worktree_advanced: bool,
    pub event: Option<&'a Event>,
    pub first_command: Option<&'a Command>,
    pub command_released: bool,
    pub lease_ended: Option<ReadyWriteResult>,
}

// Rule — Advance the Worktree, append its one Ready event, release the original command when present, and then end the lease with that event. Only an applied last write commits.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures startup_ready_finish_rule(facts, step)))]
pub fn startup_ready_finish_step<'a, Command, Event>(
    facts: &FinishStartup<'a, Command, Event>,
) -> FinishStartupStep<'a, Command, Event> {
    if !facts.worktree_advanced {
        return FinishStartupStep::AdvanceWorktree;
    }
    let Some(event) = facts.event else {
        return FinishStartupStep::AppendEvent;
    };
    if let Some(command) = facts.first_command {
        if !facts.command_released {
            return FinishStartupStep::ReleaseFirstCommand(command);
        }
    }
    match facts.lease_ended {
        None => FinishStartupStep::EndLease(event),
        Some(ReadyWriteResult::Applied) => FinishStartupStep::Committed,
        Some(ReadyWriteResult::StaleFence | ReadyWriteResult::Superseded) => {
            FinishStartupStep::Superseded
        }
    }
}

/// The two log positions of a successful StartAgent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadyLogPositions {
    pub conversation_opened: u64,
    pub status_changed: u64,
}

// Rule — A numbered startup appends exactly two events immediately after the captured log head, opening the conversation before reporting Ready. Overflow refuses the append.
#[cfg_attr(verus_keep_ghost, verus_spec(positions => ensures startup_ready_log_positions_rule(head, positions)))]
pub fn startup_ready_log_positions(head: u64) -> Option<ReadyLogPositions> {
    let conversation_opened = head.checked_add(1)?;
    let status_changed = conversation_opened.checked_add(1)?;
    Some(ReadyLogPositions {
        conversation_opened,
        status_changed,
    })
}
