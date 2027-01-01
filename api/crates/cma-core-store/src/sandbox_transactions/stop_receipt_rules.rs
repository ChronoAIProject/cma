//! Decide when the receipt of a Stop may be recorded and its Agent settled.

use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

use crate::sandbox_transactions::stop_settlement::stop_runtime_evidence_complete;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("stop_receipt_rules_spec.rs");

/// The operation that asked for a Stop, as its lease records it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StopOperation {
    pub kind: MajorOpKind,
    pub phase: OpExecPhase,
}

/// The runtime that answered a Stop.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StoppedRuntime<'a> {
    pub generation: u64,
    pub boot: &'a str,
    pub home: &'a str,
}

/// The revisions of the three parents of an Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StopParentRevisions {
    pub sandbox: u64,
    pub workspace: u64,
    pub worktree: u64,
}

// Rule — The receipt of a Stop is kept only for the executing Stop that it answers, with a complete runtime and a readable time.
#[cfg_attr(verus_keep_ghost, verus_spec(kept =>
    requires reply.requires(()), completed_at.requires(()),
        !(reply.ensures((), true) && reply.ensures((), false)),
        forall |one: Option<u64>, two: Option<u64>| #[trigger] completed_at.ensures((), one)
            && #[trigger] completed_at.ensures((), two) ==> one == two,
    ensures stop_receipt_kept_rule(operation, runtime, reply, completed_at, kept),
))]
pub fn stop_receipt_kept<F: FnOnce() -> bool, G: FnOnce() -> Option<u64>>(
    operation: StopOperation,
    runtime: StoppedRuntime<'_>,
    reply: F,
    completed_at: G,
) -> bool {
    matches!(operation.kind, MajorOpKind::StopAgent)
        && matches!(operation.phase, OpExecPhase::Executing)
        && reply()
        && stop_runtime_evidence_complete(runtime.generation, runtime.boot, runtime.home)
        && completed_at().is_some()
}

// Rule — A Stop is settled only after the reply to exactly this Stop, and only at a readable time.
#[cfg_attr(verus_keep_ghost, verus_spec(answered =>
    requires reply.requires(()), completed_at.requires(()),
        !(reply.ensures((), true) && reply.ensures((), false)),
        forall |one: Option<u64>, two: Option<u64>| #[trigger] completed_at.ensures((), one)
            && #[trigger] completed_at.ensures((), two) ==> one == two,
    ensures stop_answered_rule(reply, completed_at, answered),
))]
pub fn stop_answered<F: FnOnce() -> bool, G: FnOnce() -> Option<u64>>(
    reply: F,
    completed_at: G,
) -> bool {
    reply() && completed_at().is_some()
}

// Rule — The Agent, its three parents and its runtime are still the ones that answered the Stop. The runtime is compared last.
#[cfg_attr(verus_keep_ghost, verus_spec(kept =>
    requires runtime.requires(()), !(runtime.ensures((), true) && runtime.ensures((), false)),
    ensures stop_parents_kept_rule(same_agent, current, observed, runtime, kept),
))]
pub fn stop_parents_kept<F: FnOnce() -> bool>(
    same_agent: bool,
    current: StopParentRevisions,
    observed: StopParentRevisions,
    runtime: F,
) -> bool {
    same_agent
        && current.sandbox == observed.sandbox
        && current.workspace == observed.workspace
        && current.worktree == observed.worktree
        && runtime()
}
