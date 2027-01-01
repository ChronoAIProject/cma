//! Original legacy certification precedence and work selection.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Evidence<T> {
    Latest(T),
    Missing,
    Preparing,
    ByteLimit,
    AggregateBytes,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    Complete,
    Missing,
    Preparing,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CertificationAction<T> {
    Head(T),
    Defer(Progress),
    ByteLimit,
    AggregateBytes,
}

/// Rule — A hard byte refusal stops immediately. A pending proof survives later missing proof.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures certification_action_rule(evidence, seen, action)))]
pub fn certification_action<T>(evidence: Evidence<T>, seen: Progress) -> CertificationAction<T> {
    match evidence {
        Evidence::Latest(entry) => CertificationAction::Head(entry),
        Evidence::Missing => CertificationAction::Defer(match seen {
            Progress::Preparing => Progress::Preparing,
            _ => Progress::Missing,
        }),
        Evidence::Preparing => CertificationAction::Defer(Progress::Preparing),
        Evidence::ByteLimit => CertificationAction::ByteLimit,
        Evidence::AggregateBytes => CertificationAction::AggregateBytes,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct QuietAgent<'a> {
    pub status: &'a str,
    pub work_settled: bool,
    pub worker_lease: bool,
    pub stop_requested: bool,
    pub active_turn: bool,
    pub queued_messages: usize,
    pub head: u64,
}

/// Rule — The pause is complete only when every Agent, at whatever place, is proved or needs no proof. One pending proof outranks a missing one.
#[cfg_attr(verus_keep_ghost, verus_spec(progress => ensures certification_progress_rule(agents, progress)))]
pub fn certification_progress(agents: &[Progress]) -> Progress {
    let mut pending = false;
    let mut missing = false;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= agents.len(),
            pending == exists |i: int| 0 <= i < index && #[trigger] agents@[i] is Preparing,
            missing == exists |i: int| 0 <= i < index && #[trigger] agents@[i] is Missing,
        decreases agents.len() - index,
    ))]
    while index < agents.len() {
        let (waits, lacks) = match agents[index] {
            Progress::Complete => (false, false),
            Progress::Missing => (false, true),
            Progress::Preparing => (true, false),
        };
        pending = pending || waits;
        missing = missing || lacks;
        index += 1;
    }
    if pending {
        Progress::Preparing
    } else if missing {
        Progress::Missing
    } else {
        Progress::Complete
    }
}

/// Rule — Select the first quiet Ready or Paused Agent with a nonempty history.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures next_certification_agent_rule(previous, &agent, selected)))]
pub fn next_certification_agent<T>(previous: Option<&T>, agent: QuietAgent<'_>) -> bool {
    previous.is_none()
        && (agent.status == "ready" || agent.status == "paused")
        && agent.work_settled
        && !agent.worker_lease
        && !agent.stop_requested
        && !agent.active_turn
        && agent.queued_messages == 0
        && agent.head > 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Completion<T> {
    Certified,
    Pending,
    Missing(T),
}

/// Rule — Preserve the supplied budget refusal when at least one proof is missing and none is pending.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures certification_completion_rule(progress, budget, outcome)))]
pub fn certification_completion<T>(progress: Progress, budget: T) -> Completion<T> {
    match progress {
        Progress::Complete => Completion::Certified,
        Progress::Preparing => Completion::Pending,
        Progress::Missing => Completion::Missing(budget),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreparationOutcome {
    Progress,
    Certified,
    ByteLimit,
    Refused,
    Timeout,
}

/// Rule — Report each preparation outcome under its existing diagnostic label.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures preparation_label_rule(outcome, label)))]
pub fn preparation_label(outcome: PreparationOutcome) -> &'static str {
    match outcome {
        PreparationOutcome::Progress => "progress",
        PreparationOutcome::Certified => "certified",
        PreparationOutcome::ByteLimit => "byte_limit",
        PreparationOutcome::Refused => "refused",
        PreparationOutcome::Timeout => "timeout",
    }
}
