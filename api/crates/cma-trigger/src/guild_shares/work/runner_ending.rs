//! How work that has settled is given up to its workspace, decided from
//! the record of the Agent's work alone. Two replicas reading the same
//! record decide the same.
//!
//! Everything a workspace is told here is one of a fixed set of words and
//! sentences. No error of this service's own leaves with them.
use super::super::{
    runs::{GuildRun, GuildRunEnd},
    turns::{GuildTurnAnswer, GuildTurnLeft},
    values::{GuildValues, MAX_UNFIT_SETS},
};
use crate::guild_shares::launch::{
    refusal, GuildLaunchFinish, GuildLaunchOutcome, GuildLaunchStopReason, GuildLaunchUseState,
};
use layer2_core::sandbox::agent_io::CommandFailureCode;

/// How long the count of what a turn used is waited for once the turn
/// has ended. It can be written a little after the end.
const COUNT_WAIT_SECONDS: u64 = 10;

/// The Agent did not get to start, and trying again costs the work
/// nothing.
pub(super) const NOT_STARTED: &str = "not_started";
/// The Agent cannot work until a person changes something. One word for
/// every such reason: which of them it is says something of its owner's
/// account, and everyone in the workspace reads what is said.
pub(super) const NEEDS_PERSON: &str = "needs_person";
pub(super) const QUESTION_FAILED: &str = "question_failed";
pub(super) const GRANT_ENDED: &str = "grant_ended";
pub(super) const UNREACHABLE: &str = "unreachable";
pub(super) const TASK_REJECTED: &str = "task_rejected";
pub(super) const OUTPUT_INCOMPLETE: &str = "output_incomplete";
pub(super) const INTERRUPTED: &str = "interrupted";
#[cfg(test)]
pub(super) const TURN_FAILED: &str = "turn_failed";
pub(super) const APPROVAL_OVERDUE: &str = "approval_overdue";
pub(super) const WORKSPACE_STOPPED: &str = "workspace_stopped";
/// The Agent finished, and the workspace takes no result without a value
/// that did not go with it: none was given, what was given did not fit,
/// what was given was kept back, or the workspace did not take it.
pub(super) const VALUES_MISSING: &str = "values_missing";
pub(super) const VALUES_INVALID: &str = "values_invalid";
pub(super) const VALUES_WITHHELD: &str = "values_withheld";
pub(super) const VALUES_REFUSED: &str = "values_refused";

/// What a workspace is told in place of an answer that may not leave.
pub(super) const WITHHELD: &str = "The Agent finished this work. Its answer is kept in its \
owner's conversation with the Agent and was not sent to this workspace.";

/// The sentence that goes with a word, for the workspace's people.
pub(super) fn said(word: &str) -> &'static str {
    match word {
        NOT_STARTED => "The Agent did not get to start this work.",
        NEEDS_PERSON => "The Agent cannot work until a person changes something on its side.",
        QUESTION_FAILED => "The Agent could not ask for clarification on this ticket.",
        GRANT_ENDED => "The owner's permission for this Agent to take work has ended.",
        UNREACHABLE => {
            "The Agent's service did not reach the workspace in time and stopped the work."
        }
        TASK_REJECTED => "The task could not be given to the Agent as it is written.",
        OUTPUT_INCOMPLETE => "The Agent finished, but its answer could not be passed on whole.",
        INTERRUPTED => "The work was stopped on the Agent's side.",
        WORKSPACE_STOPPED => "The workspace was stopped, and the Agent's work for it with it.",
        APPROVAL_OVERDUE => {
            "The Agent asked its owner to approve a step and got no answer in time. \
             The work can go on once it is resumed."
        }
        VALUES_MISSING => "The Agent finished without giving the values this work requires.",
        VALUES_INVALID => {
            "The Agent finished, but the values it gave did not fit what this work requires."
        }
        VALUES_WITHHELD => {
            "The Agent finished, but a value it gave could not be cleared of credentials \
             and was not sent to this workspace."
        }
        VALUES_REFUSED => {
            "The Agent finished, but the workspace did not take the values it gave. What \
             this work requires may have changed while the Agent worked."
        }
        _ => "The Agent's turn failed.",
    }
}

/// Work that was never put to the Agent, given back at no cost to it.
pub(super) fn not_started() -> GuildRunEnd {
    GuildRunEnd::GivenBack {
        why: NOT_STARTED.to_owned(),
        counts: false,
    }
}

/// The name a command's failure is recorded under.
fn word(code: CommandFailureCode) -> Option<String> {
    let word = serde_json::to_value(code).ok()?;
    word.as_str().map(str::to_owned)
}

fn code(word: &str) -> Option<CommandFailureCode> {
    serde_json::from_value(serde_json::Value::String(word.to_owned())).ok()
}

/// Whether a failure only a person can mend stands behind `code`: the
/// owner's allowance is used up, or the Agent lacks a credential or a
/// connection its owner has to set up.
fn needs_person(code: CommandFailureCode) -> bool {
    use CommandFailureCode as Code;
    match code {
        Code::CredentialSetupRequired
        | Code::ConnectionsRequired
        | Code::OwnerBudgetExhausted
        | Code::TurnBudgetExhausted
        | Code::PlatformBudgetExhausted => true,
        Code::QueueTimeout
        | Code::SandboxReviveTimeout
        | Code::AuthorityRevoked
        | Code::AuthorityUnavailable
        | Code::AgentUnavailable
        | Code::TargetTurnChanged
        | Code::RuntimeUnavailable
        | Code::RuntimeLost
        | Code::ExecutionFailed
        | Code::BudgetUnavailable
        | Code::SessionCapacityUnavailable => false,
    }
}

/// How work whose command never took its turn is given back: the word
/// said with it, and whether the attempt is held against the work.
///
/// What passes by itself is not held against it: the share waits a while
/// before it takes work again. What needs a person is, so that the
/// workspace gives the work to a person once its attempts are used up,
/// and does not offer it again for ever with nobody the wiser. A reason
/// this version does not know is not taken to pass by itself.
fn unstarted(refused: &str) -> (&'static str, bool) {
    // Refusals that say something of the share, and nothing of the work.
    const OF_THE_SHARE: [&str; 8] = [
        refusal::NOT_TAKEN,
        refusal::WORKSPACE_MISMATCH,
        refusal::SHARE_NOT_ACTIVE,
        refusal::NOT_GRANTED,
        refusal::GRANT_MISMATCH,
        refusal::GRANT_EXPIRED,
        refusal::TOTAL_LIMIT_REACHED,
        refusal::ACCOUNT_DELETION,
    ];
    if OF_THE_SHARE.contains(&refused) {
        return (NOT_STARTED, false);
    }
    match code(refused) {
        Some(code) if needs_person(code) => (NEEDS_PERSON, true),
        Some(CommandFailureCode::ExecutionFailed) | None => (NOT_STARTED, true),
        Some(_) => (NOT_STARTED, false),
    }
}

/// Whether the count of what the turn used may still be written.
pub(super) fn awaits_count(
    run: &GuildRun,
    outcome: &GuildLaunchOutcome,
    left: Option<&GuildTurnLeft>,
) -> bool {
    if left.is_none_or(|left| left.tokens.is_some()) {
        return false;
    }
    let settled = outcome.record.settled_at.as_deref();
    let settled = settled.and_then(layer2_core::seconds_from_rfc3339);
    settled.is_some_and(|at| run.now < at + COUNT_WAIT_SECONDS)
}

/// Whether the share is to wait before it takes work again: the work
/// was given back at no cost to it because the Agent never began it.
/// Nothing that was stopped on the workspace's account makes a share
/// wait.
pub(super) fn cools(
    run: &GuildRun,
    outcome: &GuildLaunchOutcome,
    end: Option<&GuildRunEnd>,
) -> bool {
    let unstarted = outcome.record.state == GuildLaunchUseState::Refused;
    let free = matches!(end, Some(GuildRunEnd::GivenBack { counts: false, .. }));
    let stop = outcome.stop.as_ref().map(|stop| stop.reason);
    let own = stop.is_none_or(|reason| reason == GuildLaunchStopReason::Unstarted);
    unstarted && free && own && !run.halted
}

/// How work whose record has settled is given up. `None` when the
/// workspace took the work back before the turn stopped: it is told
/// nothing. `left` is what the turn left, for work that took a turn.
/// `halted` when the workspace was stopped while the work was held: the
/// work was stopped for that, and is given back with what it used.
pub(super) fn decide(
    outcome: &GuildLaunchOutcome,
    left: Option<&GuildTurnLeft>,
    halted: bool,
) -> Option<GuildRunEnd> {
    let record = &outcome.record;
    let stop = outcome.stop.as_ref().map(|stop| stop.reason);
    let back = |why: &str, counts| {
        let why = why.to_owned();
        Some(GuildRunEnd::GivenBack { why, counts })
    };
    let failed = |code: &str, again| {
        let code = code.to_owned();
        Some(GuildRunEnd::Failed { code, again })
    };
    match record.state {
        GuildLaunchUseState::Refused => {
            use crate::rules::{guild_refused_run, GuildTurnSettlement};
            let refused = record.refusal.as_deref().unwrap_or_default();
            match guild_refused_run(
                refused,
                halted,
                stop == Some(GuildLaunchStopReason::Unstarted),
                unstarted(refused),
            ) {
                GuildTurnSettlement::Failed { code, again } => failed(code, again),
                GuildTurnSettlement::GivenBack { why, counts } => back(why, counts),
                GuildTurnSettlement::Finished => {
                    unreachable!("a refused run has no completed turn")
                }
            }
        }
        GuildLaunchUseState::Ended => {
            use crate::rules::{guild_ended_run, GuildEndedOutcome, GuildTurnSettlement};
            // Failure words come from the retained command's Serde representation.
            let failure_word = match outcome.finish {
                Some(GuildLaunchFinish::Failed(code)) => code.and_then(word),
                _ => None,
            };
            let state = match outcome.finish {
                Some(GuildLaunchFinish::Completed) => GuildEndedOutcome::Completed {
                    answer_usable: matches!(
                        left.map(|left| &left.answer),
                        Some(GuildTurnAnswer::Whole(_) | GuildTurnAnswer::Unread)
                    ),
                },
                Some(GuildLaunchFinish::Failed(code)) => GuildEndedOutcome::Failed {
                    needs_person: code.is_some_and(needs_person),
                    revoked: code == Some(CommandFailureCode::AuthorityRevoked),
                    budget_unavailable: code == Some(CommandFailureCode::BudgetUnavailable),
                    word: failure_word.as_deref(),
                },
                Some(GuildLaunchFinish::Cancelled) | None => GuildEndedOutcome::Interrupted,
            };
            match guild_ended_run(state) {
                GuildTurnSettlement::Finished => Some(GuildRunEnd::Done { withheld: false }),
                GuildTurnSettlement::Failed { code, again } => failed(code, again),
                GuildTurnSettlement::GivenBack { why, counts } => back(why, counts),
            }
        }
        GuildLaunchUseState::Stopped => {
            use crate::rules::{guild_stopped_run, GuildStoppedCause, GuildStoppedRun};
            let cause = match stop {
                Some(GuildLaunchStopReason::Withdrawn) => GuildStoppedCause::Withdrawn,
                Some(GuildLaunchStopReason::ApprovalOverdue) => GuildStoppedCause::ApprovalOverdue,
                Some(GuildLaunchStopReason::Unreachable) => GuildStoppedCause::Unreachable,
                Some(GuildLaunchStopReason::Unstarted) | None => GuildStoppedCause::Other,
            };
            match guild_stopped_run(cause, halted, outcome.grant_ended) {
                GuildStoppedRun::Silent => None,
                GuildStoppedRun::Waiting => Some(GuildRunEnd::Waiting),
                GuildStoppedRun::GiveBack(reason) => back(reason, false),
                GuildStoppedRun::Interrupted => failed(INTERRUPTED, false),
            }
        }
        // Work that has not settled is given up in no way yet.
        GuildLaunchUseState::Admitted | GuildLaunchUseState::Started => None,
    }
}

/// What a workspace is told in place of an ending it refused for good,
/// when there is something else to say. Only work the Agent finished has
/// that: left untold, the workspace would give out again what is done
/// already once it stops waiting. `unfinished` when it refused because
/// work that came of this work is still open, which it then waits for.
/// Refused that way too, or for any other reason, the work is told as
/// failed and not to be tried again.
pub(super) fn instead(refused: &GuildRunEnd, unfinished: bool) -> Option<GuildRunEnd> {
    match refused {
        GuildRunEnd::Done { .. } if unfinished => Some(GuildRunEnd::WaitingForWork),
        GuildRunEnd::Done { .. } | GuildRunEnd::WaitingForWork => Some(GuildRunEnd::Failed {
            code: OUTPUT_INCOMPLETE.to_owned(),
            again: false,
        }),
        GuildRunEnd::WaitingForAnswer { .. } => Some(GuildRunEnd::GivenBack {
            why: QUESTION_FAILED.into(),
            counts: true,
        }),
        GuildRunEnd::GivenBack { .. } | GuildRunEnd::Failed { .. } | GuildRunEnd::Waiting => None,
    }
}

/// What stands in for finished work that owes its workspace a value: the
/// turn gave no set that was taken, and the workspace takes no result
/// without one. `None` when the work owes none as far as is known here.
/// Another attempt may do better only where the turn did not use up its
/// tries and nothing was kept back.
pub(super) fn owed(values: Option<&GuildValues>) -> Option<GuildRunEnd> {
    let values = values.filter(|values| values.required && values.taken.is_none())?;
    let (code, again) = if values.withheld {
        (VALUES_WITHHELD, false)
    } else if values.unfit >= MAX_UNFIT_SETS {
        (VALUES_INVALID, false)
    } else {
        (VALUES_MISSING, true)
    };
    let code = code.to_owned();
    Some(GuildRunEnd::Failed { code, again })
}

/// What a workspace is told in place of a result it refused for a value.
/// Work whose turn gave values is told that they were not taken, or that
/// one is missing: what the workspace asks for is not what the turn was
/// held against, and the next attempt is held against what it asks for
/// then. Work whose turn gave none is told as any result that is refused.
pub(super) fn unvalued(refused: &GuildRunEnd, values: Option<&GuildValues>) -> Option<GuildRunEnd> {
    let (GuildRunEnd::Done { .. }, Some(values)) = (refused, values) else {
        return instead(refused, false);
    };
    let code = match values.taken {
        Some(_) => VALUES_REFUSED,
        None => VALUES_MISSING,
    };
    Some(GuildRunEnd::Failed {
        code: code.to_owned(),
        again: true,
    })
}
