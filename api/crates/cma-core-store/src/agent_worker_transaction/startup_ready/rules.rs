//! When a started Agent is proved ready, and what its publication answers.
use cma_kit_mongo::guarded::{FenceCheck, TransitionOutcome};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The conversation that a runtime opened.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ProvedOpen<'a> {
    pub agent: &'a str,
    pub effect: &'a str,
    pub fence: u64,
    pub generation: u64,
}

/// The open that a claimed startup asked for. `generation` is the one before it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct AskedOpen<'a> {
    pub kind: MajorOpKind,
    pub phase: OpExecPhase,
    pub agent: &'a str,
    pub effect: &'a str,
    pub fence: u64,
    pub generation: Option<u64>,
}

// Rule — A proof belongs to the executing Start with this Agent, effect and fence, and opens the next generation. The first generation is 1.
#[cfg_attr(verus_keep_ghost, verus_spec(proved => ensures ready_open_rule(*proof, *asked, proved)))]
pub fn open_proved(proof: &ProvedOpen<'_>, asked: &AskedOpen<'_>) -> bool {
    let before = match asked.generation {
        Some(before) => before,
        None => 0,
    };
    matches!(asked.kind, MajorOpKind::StartAgent)
        && matches!(asked.phase, OpExecPhase::Executing)
        && proof.agent == asked.agent
        && proof.effect == asked.effect
        && proof.fence == asked.fence
        && matches!(before.checked_add(1), Some(next) if next == proof.generation)
}

/// Where a Worktree is and where it starts.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct CheckedOut<'a> {
    pub path: &'a str,
    pub branch: &'a str,
    pub base: &'a str,
}

// Rule — The proved Worktree has the path of the claim and the branch of the effect, and starts at the resolved commit of its Workspace. A stored base commit is kept.
#[cfg_attr(verus_keep_ghost, verus_spec(proved => ensures ready_tree_rule(*tree, path, branch, resolved, stored, proved)))]
pub fn tree_opened(
    tree: &CheckedOut<'_>,
    path: &str,
    branch: &str,
    resolved: Option<&str>,
    stored: &str,
) -> bool {
    tree.path == path
        && tree.branch == branch
        && match resolved {
            Some(resolved) => tree.base == resolved,
            None => false,
        }
        && (stored == "" || stored == tree.base)
}

/// The Worktree that a claim expects, with the resolved commit of its Workspace and its own stored base commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ExpectedTree<'a> {
    pub path: &'a str,
    pub branch: &'a str,
    pub resolved: Option<&'a str>,
    pub stored: &'a str,
}

// Rule — A start is proved only by its own open, an accepted request digest and conversation name, and the Worktree of its claim.
#[cfg_attr(verus_keep_ghost, verus_spec(proved => ensures ready_proof_rule(proof, asked, digest, named, tree, expected, proved)))]
pub fn ready_proved(
    proof: &ProvedOpen<'_>,
    asked: &AskedOpen<'_>,
    digest: bool,
    named: bool,
    tree: &CheckedOut<'_>,
    expected: &ExpectedTree<'_>,
) -> bool {
    open_proved(proof, asked)
        && digest
        && named
        && tree_opened(
            tree,
            expected.path,
            expected.branch,
            expected.resolved,
            expected.stored,
        )
}

/// What an open request names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct OpenRequest<'a> {
    pub operation: &'a str,
    pub agent: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub base: &'a str,
    pub digest: &'a str,
}

// Rule — The stored request is the proved one: the same provenance, operation, Agent, Workspace, Worktree, commit and digest.
#[cfg_attr(verus_keep_ghost, verus_spec(proved => ensures ready_request_rule(provenance, *stored, *expected, proved)))]
pub fn request_proved(
    provenance: bool,
    stored: &OpenRequest<'_>,
    expected: &OpenRequest<'_>,
) -> bool {
    provenance
        && stored.operation == expected.operation
        && stored.agent == expected.agent
        && stored.workspace == expected.workspace
        && stored.worktree == expected.worktree
        && stored.base == expected.base
        && stored.digest == expected.digest
}

// Rule — An Agent that changed after the given time keeps the time of its change.
#[cfg_attr(verus_keep_ghost, verus_spec(later => ensures ready_time_rule(changed, now, later)))]
pub fn changed_later(changed: Option<u64>, now: Option<u64>) -> bool {
    match (changed, now) {
        (Some(changed), Some(now)) => changed > now,
        (Some(_), None) => true,
        (None, _) => false,
    }
}

/// What the publication of a started Agent answers.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReadyAnswer {
    Committed,
    Replayed,
    Unresolved,
    StaleFence,
    Superseded,
}

// Rule — A claim is refused below a later fence as stale, and after the end of its operation as superseded.
#[cfg_attr(verus_keep_ghost, verus_spec(refused => ensures ready_fence_rule(check, refused)))]
pub fn fence_refusal(check: FenceCheck) -> Option<ReadyAnswer> {
    match check {
        FenceCheck::Current => None,
        FenceCheck::StaleFence => Some(ReadyAnswer::StaleFence),
        FenceCheck::Superseded => Some(ReadyAnswer::Superseded),
    }
}

// Rule — A write that did not apply is refused as stale only for a later fence, and else as superseded.
#[cfg_attr(verus_keep_ghost, verus_spec(refused => ensures ready_write_rule(outcome, refused)))]
pub fn write_refusal(outcome: TransitionOutcome) -> Option<ReadyAnswer> {
    match outcome {
        TransitionOutcome::Applied => None,
        TransitionOutcome::StaleFence => Some(ReadyAnswer::StaleFence),
        TransitionOutcome::Superseded => Some(ReadyAnswer::Superseded),
    }
}

// Rule — The publication ends with the release of its lease. Without that release nothing of it may be committed.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures ready_end_rule(released, answer)))]
pub fn finished(released: TransitionOutcome) -> ReadyAnswer {
    match released {
        TransitionOutcome::Applied => ReadyAnswer::Committed,
        TransitionOutcome::Superseded | TransitionOutcome::StaleFence => ReadyAnswer::Superseded,
    }
}
