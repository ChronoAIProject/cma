//! Decide which numbered step of an Agent one worker publication ends.

use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus, OpExecPhase};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The numbered operation that an Agent holds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct HeldStep<'a> {
    pub kind: MajorOpKind,
    pub phase: OpExecPhase,
    pub fence: u64,
    pub owner: &'a str,
}

/// The step that a publication ends. `latest` is the last operation fence of its Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct EndedStep<'a> {
    pub kind: MajorOpKind,
    pub latest: u64,
    pub fence: u64,
    pub holder: &'a str,
}

/// The base commit that a publication reads and writes in the Worktree of its Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct BaseWrite<'a> {
    pub stored_base: &'a str,
    pub stored_revision: u64,
    /// The expected revision and the new base of a Worktree write.
    pub next: Option<(u64, &'a str)>,
}

/// The publication of a startup that waits for its Workspace again.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct WaitedStep {
    pub current: AgentStatus,
    pub next: AgentStatus,
    pub starts: bool,
    pub untouched: bool,
    pub logs: usize,
    pub writes_worktree: bool,
    pub writes_event: bool,
}

// Rule — A publication ends exactly the executing operation of its kind, with the last fence of the Agent, under its own fence and holder.
#[cfg_attr(verus_keep_ghost, verus_spec(ends => ensures ended_step_rule(held, ended, ends)))]
pub fn ends_step(held: Option<&HeldStep<'_>>, ended: &EndedStep<'_>) -> bool {
    match held {
        None => false,
        Some(held) => {
            held.kind as u8 == ended.kind as u8
                && matches!(held.phase, OpExecPhase::Executing)
                && held.fence == ended.latest
                && held.fence == ended.fence
                && held.owner == ended.holder
        }
    }
}

// Rule — A numbered Stop is published only from a stopping to a stopped Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(stops => ensures published_stop_rule(current, next, numbered, stops)))]
pub fn stop_published(current: AgentStatus, next: AgentStatus, numbered: bool) -> bool {
    matches!(current, AgentStatus::Stopping) && matches!(next, AgentStatus::Stopped) && numbered
}

// Rule — A startup binds its Workspace once: it writes the first base commit over the Worktree revision that it read.
#[cfg_attr(verus_keep_ghost, verus_spec(binds => ensures bound_base_rule(current, starts, base, binds)))]
pub fn binds_base(current: AgentStatus, starts: bool, base: &BaseWrite<'_>) -> bool {
    let first = match base.next {
        None => false,
        Some((expected, next)) => expected == base.stored_revision && !(next == ""),
    };
    matches!(current, AgentStatus::Starting) && starts && base.stored_base == "" && first
}

// Rule — An untouched startup waits again without a log, a Worktree or an event, and is ready no earlier than its publication.
#[cfg_attr(verus_keep_ghost, verus_spec(waits =>
    requires crate::rules::answers_one_result_for(not_before, ready, appended),
    ensures repeated_wait_rule(step, ready, appended, not_before, waits),
))]
pub fn waits_again<T>(
    step: &WaitedStep,
    ready: &T,
    appended: &T,
    not_before: impl FnOnce(&T, &T) -> bool,
) -> bool {
    matches!(step.current, AgentStatus::Starting)
        && matches!(step.next, AgentStatus::Starting)
        && step.starts
        && step.untouched
        && step.logs == 0
        && !step.writes_worktree
        && !step.writes_event
        && not_before(ready, appended)
}

// Rule — A publication without a runtime effect needs a live work lease: an untouched startup, or a Stop that adds no receipt after a runtime was touched.
#[cfg_attr(verus_keep_ghost, verus_spec(needed => ensures publication_live_lease_rule(starts, stops, untouched, same_receipts, needed)))]
pub fn needs_live_lease(starts: bool, stops: bool, untouched: bool, same_receipts: bool) -> bool {
    (starts && untouched) || (stops && !untouched && same_receipts)
}
