#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observation_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkspaceObservationWrite {
    Disabled,
    FirstFailure,
    TerminalFailure,
}

// Rule — CLAUDE.md §5, lifecycle transitions name their observed progress. Keep
// all the fields of a correlated observation and use the fallback only when absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_observation_fallback_rule(reported, fallback, result)))]
pub fn workspace_observation_or<T>(reported: Option<T>, fallback: T) -> T {
    match reported {
        Some(observation) => observation,
        None => fallback,
    }
}

// Rule — CLAUDE.md §5, The database is the only authority. Record a Workspace
// failure only against a parent captured by the claim for that same Workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_observation_claim_rule(claimed, workspace, result)))]
pub fn workspace_observation_claim_matches(claimed: Option<&str>, workspace: &str) -> bool {
    claimed == Some(workspace)
}

// Rule — CLAUDE.md §5, lifecycle transitions report settled progress. A
// retryable failure can record the first sample, but never a terminal sample.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_observation_write_rule(enabled, retryable, result)))]
pub fn workspace_observation_write(enabled: bool, retryable: bool) -> WorkspaceObservationWrite {
    if !enabled {
        WorkspaceObservationWrite::Disabled
    } else if retryable {
        WorkspaceObservationWrite::FirstFailure
    } else {
        WorkspaceObservationWrite::TerminalFailure
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkspaceObservationCapture {
    Observe,
    PassThrough,
}

// Rule — CLAUDE.md §5, lifecycle transitions name their observed progress. A
// worker opens the diagnostic observation scope only when its flag is enabled.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_observation_capture_rule(enabled, result)))]
pub fn workspace_observation_capture(enabled: bool) -> WorkspaceObservationCapture {
    if enabled {
        WorkspaceObservationCapture::Observe
    } else {
        WorkspaceObservationCapture::PassThrough
    }
}
