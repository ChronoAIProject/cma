//! Decide how long a retained connection failure may delay the next worker claim.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The stored command admission counter of one Agent row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum CommandCounter {
    Absent,
    Signed(i64),
    Other,
}

/// Which observation proves the failure of this publication.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureEvidence {
    PublishedLog,
    RepeatedMarker,
}

/// The published Agent after its failed connection step. Times are in seconds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct FailedRetry<'a> {
    pub class: &'a str,
    pub reattachable: bool,
    pub leased: bool,
    pub appended_at: Option<u64>,
    pub ready_at: Option<u64>,
}

/// The command admission and parent revisions that the failed inspection read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ObservedParents {
    pub command_generation: u64,
    pub sandbox: u64,
    pub workspace: u64,
    pub worktree: u64,
}

/// One stored pacing hint. Its end is in seconds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StoredPacing<'a> {
    pub class: &'a str,
    pub agent_revision: u64,
    pub parents: ObservedParents,
    pub attempts: u32,
    pub repeats: u32,
    pub ready_at: &'a str,
    pub until: Option<u64>,
}

/// The current work of the Agent that a hint may delay.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct PacedWork<'a> {
    pub reattachable: bool,
    pub ready_at: &'a str,
    pub attempts: u32,
}

/// How a stored hint changes the claim of its Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Ordinary,
    Hold,
    Wake,
}

// Rule — A missing command counter is zero; only a nonnegative 64-bit value is a counter.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pacing_command_counter_rule(stored, result)))]
pub fn command_counter(stored: CommandCounter) -> Option<u64> {
    match stored {
        CommandCounter::Absent => Some(0),
        CommandCounter::Signed(value) if value >= 0 => Some(value as u64),
        _ => None,
    }
}

// Rule — Only a runtime outage or a parent that is not ready delays a retry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pacing_class_rule(class, result)))]
pub fn paced_class(class: &str) -> bool {
    class == "agent_runtime_unavailable" || class == "agent_parent_not_ready"
}

// Rule — Exactly one failure is evidence: one published log, or the repeated marker of an empty batch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pacing_evidence_rule(logs, repeated, result)))]
pub fn failure_evidence(logs: usize, repeated: bool) -> Option<FailureEvidence> {
    if logs == 1 && !repeated {
        Some(FailureEvidence::PublishedLog)
    } else if logs == 0 && repeated {
        Some(FailureEvidence::RepeatedMarker)
    } else {
        None
    }
}

// Rule — Only the historical failed publish_connection step is a connection failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pacing_failure_step_rule(kind, step, result)))]
pub fn connection_failure_step(kind: Option<&str>, step: Option<&str>) -> bool {
    kind == Some("work_step_failed") && step == Some("publish_connection")
}

// Rule — An unleased, reattachable Agent is paced from its own delay, which is 1 to 299 seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pacing_base_rule(retry, result)))]
pub fn pacing_base(retry: &FailedRetry<'_>) -> Option<u64> {
    let (Some(appended), Some(ready)) = (retry.appended_at, retry.ready_at) else {
        return None;
    };
    if paced_class(retry.class)
        && retry.reattachable
        && !retry.leased
        && ready > appended
        && ready - appended < 300
    {
        Some(ready - appended)
    } else {
        None
    }
}

// Rule — A repeat continues only the hint of the directly preceding failure with unchanged parents.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pacing_repeats_rule(previous, class, observed, next_revision, next_attempts, result)))]
pub fn pacing_repeats(
    previous: Option<StoredPacing<'_>>,
    class: &str,
    observed: &ObservedParents,
    next_revision: u64,
    next_attempts: u32,
) -> u32 {
    match previous {
        Some(previous)
            if previous.class == class
                && previous.parents.command_generation == observed.command_generation
                && previous.parents.sandbox == observed.sandbox
                && previous.parents.workspace == observed.workspace
                && previous.parents.worktree == observed.worktree
                && previous.agent_revision.checked_add(2) == Some(next_revision)
                && previous.attempts.checked_add(1) == Some(next_attempts)
                && previous.repeats <= 4 =>
        {
            if previous.repeats < 4 {
                previous.repeats + 1
            } else {
                4
            }
        }
        _ => 0,
    }
}

// Rule — Each repeat doubles the delay, up to sixteen times and never above 300 seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pacing_delay_rule(base, repeats, result)))]
pub fn pacing_delay(base: u64, repeats: u32) -> u64 {
    if base >= 300 {
        return 300;
    }
    let delay = match repeats {
        0 => base,
        1 => base * 2,
        2 => base * 4,
        3 => base * 8,
        _ => base * 16,
    };
    if delay < 300 {
        delay
    } else {
        300
    }
}

/// The latest end of a delay that is recorded now.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum LatestDelay<'a> {
    Second(u64),
    /// The current time is not readable, so it is kept as written.
    Unread(&'a str),
}

// Rule — The latest delay ends 300 seconds after the current time and never passes the last second; an unreadable time stays as written.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pacing_latest_rule(now, seconds, result)))]
pub fn latest_delay<'a>(now: &'a str, seconds: Option<u64>) -> LatestDelay<'a> {
    match seconds {
        Some(seconds) if seconds <= u64::MAX - 300 => LatestDelay::Second(seconds + 300),
        Some(_) => LatestDelay::Second(u64::MAX),
        None => LatestDelay::Unread(now),
    }
}

// Rule — A hint delays only the exact attempt that it recorded, until its end at most 300 seconds away.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pacing_applies_rule(pacing, work, now, result)))]
pub fn pacing_applies(pacing: &StoredPacing<'_>, work: &PacedWork<'_>, now: Option<u64>) -> bool {
    let (Some(now), Some(until)) = (now, pacing.until) else {
        return false;
    };
    paced_class(pacing.class)
        && work.reattachable
        && pacing.ready_at == work.ready_at
        && pacing.attempts == work.attempts
        && pacing.repeats <= 4
        && until > now
        && until - now <= 300
}

// Rule — A new Agent revision or a new command admission wakes the work.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pacing_agent_unchanged_rule(pacing, agent_revision, command_generation, result)))]
pub fn agent_unchanged(
    pacing: &StoredPacing<'_>,
    agent_revision: u64,
    command_generation: Option<u64>,
) -> bool {
    pacing.agent_revision == agent_revision
        && command_generation == Some(pacing.parents.command_generation)
}

// Rule — A parent is unchanged only when its envelope and its record both keep the observed revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pacing_parent_unchanged_rule(observed, envelope, record, result)))]
pub fn parent_unchanged(observed: i64, envelope: Option<i64>, record: Option<i64>) -> bool {
    envelope == Some(observed) && record == Some(observed)
}

// Rule — A held Agent has no ready time. A woken one is ready now, and any other keeps its stored time.
#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures paced_ready_rule(decision, stored, now, ready)))]
pub fn paced_ready<T>(decision: Decision, stored: T, now: T) -> Option<T> {
    match decision {
        Decision::Ordinary => Some(stored),
        Decision::Wake => Some(now),
        Decision::Hold => None,
    }
}
