//! Choose what a Pause or Revive command may start, whom it asks and how often its transaction runs.

#[cfg(verus_keep_ghost)]
use super::aggregate_commit::rules::one_judgement;
use crate::sandbox_storage::retirement_receipt::rules::TRANSACTION_ATTEMPTS;
use cma_kit_mongo::transactions::CommitResolution;
use cma_operation_runner::fenced_timeout::RollbackCause;
use cma_sandbox_domain::admission::AdmissionRequest;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::SandboxStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_command_rules_spec.rs");

/// What the command asks for.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandAction {
    Pause,
    Revive,
}

/// Who sends the command.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandOrigin {
    Caller,
    Control,
    LostRevive,
}

/// Whether the command names the Sandbox that its caller holds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandTarget {
    Held,
    Missing,
    Changed,
}

/// Whether the command starts an operation of its own.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FreshCommand {
    Start {
        request: AdmissionRequest<'static>,
        kind: MajorOpKind,
    },
    NotEligible,
    /// The command repeats or cancels the operation that is there.
    Continue,
}

/// Why a credit stop does not pause its Sandbox now.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreditHold {
    Busy,
    StandingUnconfirmed,
}

/// What a caller learns when its Pause was not staged.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnstagedPause {
    NotEligible,
    Conflict,
}

/// What a command did with its Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandAnswer {
    Scheduled,
    AlreadyScheduled,
    AlreadySatisfied,
    NotEligible,
}

/// Rule — A command for another Sandbox or another owner finds nothing. A command that names a revision is a conflict at every other one.
#[cfg_attr(verus_keep_ghost, verus_spec(target => ensures command_target_rule(held, named, revision, expected, target)))]
pub fn command_target(
    held: (&str, &str),
    named: (&str, &str),
    revision: u64,
    expected: Option<u64>,
) -> CommandTarget {
    if held.0 != named.0 || held.1 != named.1 {
        return CommandTarget::Missing;
    }
    match expected {
        Some(expected) if expected != revision => CommandTarget::Changed,
        _ => CommandTarget::Held,
    }
}

/// Rule — Only the Pause of an active Sandbox and the Revive of a paused one start an operation, and only when the Sandbox is eligible. Nothing else asks for the eligibility.
#[cfg_attr(verus_keep_ghost, verus_spec(fresh =>
    requires command_is_fresh(action, status) ==> eligible.requires((action,)) && one_judgement(eligible, action),
    ensures fresh_command_rule(action, status, eligible, fresh)
))]
pub fn fresh_command(
    action: CommandAction,
    status: SandboxStatus,
    eligible: impl FnOnce(CommandAction) -> bool,
) -> FreshCommand {
    let start = match (action, status) {
        (CommandAction::Pause, SandboxStatus::Active) => FreshCommand::Start {
            request: AdmissionRequest::Pause,
            kind: MajorOpKind::PauseSandbox,
        },
        (CommandAction::Revive, SandboxStatus::Paused) => FreshCommand::Start {
            request: AdmissionRequest::Revive,
            kind: MajorOpKind::ReviveSandbox,
        },
        _ => return FreshCommand::Continue,
    };
    if eligible(action) {
        start
    } else {
        FreshCommand::NotEligible
    }
}

/// Rule — Every Revive that writes asks for the standing of the payer, also one that only cancels a Pause. A Pause asks nobody.
#[cfg_attr(verus_keep_ghost, verus_spec(asks => ensures command_payer_rule(action, asks)))]
pub fn command_asks_payer(action: CommandAction) -> bool {
    matches!(action, CommandAction::Revive)
}

/// Rule — Only the Revive of a lost runtime repeats its transaction, within the common bound. Every other command has one attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(attempts => ensures command_attempts_rule(origin, attempts)))]
pub fn command_attempts(origin: CommandOrigin) -> usize {
    match origin {
        CommandOrigin::LostRevive => TRANSACTION_ATTEMPTS,
        CommandOrigin::Caller | CommandOrigin::Control => 1,
    }
}

/// Rule — A stored control learns that a busy Sandbox is not eligible now. Every other Pause that was not staged is a conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures unstaged_pause_rule(hold, origin, answer)))]
pub fn unstaged_pause(hold: CreditHold, origin: CommandOrigin) -> UnstagedPause {
    if matches!(hold, CreditHold::Busy) && matches!(origin, CommandOrigin::Control) {
        UnstagedPause::NotEligible
    } else {
        UnstagedPause::Conflict
    }
}

/// What the command can do after sending its commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CommandCommit<T, R, E> {
    Written(T),
    Repeat,
    Unknown(T, R, E),
    Failed(E),
}

/// Rule — A committed command returns its result. Only a confirmed retry repeats. An unknown commit keeps its result, receipt and error for readback. A failed commit returns its error.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures command_commit_rule(commit, result, receipt, step)))]
pub fn command_commit<T, R, E>(
    commit: CommitResolution<E>,
    result: T,
    receipt: R,
) -> CommandCommit<T, R, E> {
    match commit {
        CommitResolution::Committed => CommandCommit::Written(result),
        CommitResolution::Retry(_) => CommandCommit::Repeat,
        CommitResolution::Unknown(error) => CommandCommit::Unknown(result, receipt, error),
        CommitResolution::Failed(error) => CommandCommit::Failed(error),
    }
}

/// Rule — Only the Revive of a lost runtime gives the Agents that its predecessor parked a new lease.
#[cfg_attr(verus_keep_ghost, verus_spec(readmits => ensures revive_readmission_rule(origin, readmits)))]
pub fn revive_readmits_agents(origin: CommandOrigin) -> bool {
    matches!(origin, CommandOrigin::LostRevive)
}

/// Rule — A cancelled Pause rolls back with a refused effect as its cause. Every other cancellation keeps the phase and the cause of its operation.
#[cfg_attr(verus_keep_ghost, verus_spec(cause => ensures cancellation_cause_rule(cancels_pause, cause)))]
pub fn cancellation_cause(cancels_pause: bool) -> Option<RollbackCause> {
    if cancels_pause {
        Some(RollbackCause::EffectRefused)
    } else {
        None
    }
}

/// Rule — A command started an operation only when it scheduled one now.
#[cfg_attr(verus_keep_ghost, verus_spec(started => ensures command_started_rule(answer, started)))]
pub fn command_started(answer: CommandAnswer) -> bool {
    matches!(answer, CommandAnswer::Scheduled)
}
