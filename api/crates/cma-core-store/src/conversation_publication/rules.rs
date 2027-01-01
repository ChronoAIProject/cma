//! Decide the steps of one conversation write on a log without segments, and what binds it.
use crate::agent_log_segments::conversation::rules::InstalledCheckpoint;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What happens next in the transaction of one write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TurnStep {
    /// Prove the writer and lock its Sandbox.
    Admit,
    /// Stage the money of the turn.
    Pay,
    /// Ask whether the approval still takes an answer.
    Ask,
    /// End the write, because its answer came too late.
    End,
    /// Bind the command.
    Bind,
}

/// What this transaction has done for the write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct TurnProgress {
    pub admitted: bool,
    pub paid: bool,
    /// Whether the approval takes the answer. `None` before it was asked.
    pub accepted: Option<bool>,
}

// Rule — A write is admitted first, unless it settles the capacity of its log. Then its money is staged, then the approval that it answers is asked. Only an observed refusal ends the write, and nothing is bound after it.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures turn_step_rule(settles, answers, done, step)))]
pub fn turn_step(settles: bool, answers: bool, done: TurnProgress) -> TurnStep {
    if !settles && !done.admitted {
        return TurnStep::Admit;
    }
    if !done.paid {
        return TurnStep::Pay;
    }
    match done.accepted {
        Some(false) => TurnStep::End,
        Some(true) => TurnStep::Bind,
        None => {
            if answers {
                TurnStep::Ask
            } else {
                TurnStep::Bind
            }
        }
    }
}

/// Whether a write may start now.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContextBoundary {
    ReadCommands,
    Open,
    Conflict,
}

// Rule — A new context starts only while no command is unsettled. Every other write asks nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(boundary => ensures context_boundary_rule(renews, unsettled, boundary)))]
pub fn context_boundary(renews: bool, unsettled: Option<bool>) -> ContextBoundary {
    if !renews {
        return ContextBoundary::Open;
    }
    match unsettled {
        None => ContextBoundary::ReadCommands,
        Some(true) => ContextBoundary::Conflict,
        Some(false) => ContextBoundary::Open,
    }
}

/// The fields and values that find an unsettled command.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct UnsettledCommands {
    pub agent: &'static str,
    pub status: &'static str,
    /// A command with one of these has ended.
    pub settled: [&'static str; 4],
}

// Rule — A command is unsettled until it is completed, failed, cancelled or interrupted.
#[cfg_attr(verus_keep_ghost, verus_spec(query => ensures unsettled_commands_rule(query)))]
pub fn unsettled_commands() -> UnsettledCommands {
    UnsettledCommands {
        agent: "agent_id",
        status: "status",
        settled: ["completed", "failed", "cancelled", "interrupted"],
    }
}

/// How a write treats the log and the stored checkpoint.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LegacyPlan {
    /// Only the proof at the present head counts. The whole log is never read.
    pub head_only: bool,
    /// The stored checkpoint is carried to the new Agent.
    pub carries: bool,
}

// Rule — A settlement never reads the whole log, and a checkpoint is carried only when none is installed.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures legacy_plan_rule(installs, plan)))]
pub fn legacy_plan(installs: InstalledCheckpoint) -> LegacyPlan {
    LegacyPlan {
        head_only: matches!(installs, InstalledCheckpoint::Settlement),
        carries: matches!(installs, InstalledCheckpoint::Carried),
    }
}
