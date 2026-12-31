//! Qualify retained Workspace and Agent trash receipts before releasing their sources.

use crate::admission::JournalStatus;
use crate::decisions::safe_component;
use crate::enforcement::exact_bytes;

#[cfg(verus_keep_ghost)]
include!("retained_trash_source_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct HistoricalRemoval<'a> {
    pub operation: &'a [u8],
    pub workspace: &'a [u8],
    pub kind: &'a [u8],
    pub status: JournalStatus,
    pub sandbox: &'a [u8],
}

/// The historical removal must be completed and belong to the named operation and sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures historical_removal_rule(stored, expected, result)))]
pub fn historical_removal_matches(
    stored: HistoricalRemoval<'_>,
    expected: (&[u8], &[u8], &[u8]),
) -> bool {
    exact_bytes(stored.operation, expected.0)
        && exact_bytes(stored.workspace, expected.1)
        && exact_bytes(stored.kind, b"remove")
        && matches!(stored.status, JournalStatus::Completed)
        && exact_bytes(stored.sandbox, expected.2)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexedTrashSource {
    RemovedWorkspace,
    DiscardedInitialization,
    PurgedAgentSlot,
    Unqualified,
}

/// Only the three retained action, scope, and outcome combinations can authorize reclaiming trash.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_trash_source_rule(action@, outcome, scope, code, result)))]
pub fn indexed_trash_source(
    action: &[u8],
    outcome: Option<&str>,
    scope: Option<&str>,
    code: Option<&str>,
) -> IndexedTrashSource {
    if retained_workspace_marker(outcome, "completed")
        && retained_workspace_marker(scope, "workspace")
        && exact_bytes(action, b"remove_workspace")
    {
        IndexedTrashSource::RemovedWorkspace
    } else if retained_workspace_marker(outcome, "failed")
        && retained_workspace_marker(scope, "workspace")
        && retained_workspace_marker(code, "workspace_initialize_discarded")
        && exact_bytes(action, b"initialize_workspace")
    {
        IndexedTrashSource::DiscardedInitialization
    } else if retained_workspace_marker(outcome, "completed")
        && retained_workspace_marker(scope, "agent_slot")
        && exact_bytes(action, b"purge_agent_slot")
    {
        IndexedTrashSource::PurgedAgentSlot
    } else {
        IndexedTrashSource::Unqualified
    }
}

/// An observed marker belongs only to the exact named Workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_workspace_marker_rule(observed, workspace@, result)))]
pub fn retained_workspace_marker(observed: Option<&str>, workspace: &str) -> bool {
    match observed {
        Some(observed) => observed == workspace,
        None => false,
    }
}

/// A removal receipt, scope and observed marker must all name the same Workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_workspace_removal_rule(receipt, operation@, scope, observed, result)))]
pub fn indexed_workspace_removal_matches(
    receipt: (&[u8], &str),
    operation: &[u8],
    scope: Option<&str>,
    observed: Option<&str>,
) -> bool {
    exact_bytes(receipt.0, operation)
        && retained_workspace_marker(scope, receipt.1)
        && retained_workspace_marker(observed, receipt.1)
}

/// An interrupted initialization requires an observed owner in the same retained scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_workspace_discard_rule(scope, observed, result)))]
pub fn indexed_workspace_discard_matches(scope: Option<&str>, observed: Option<&str>) -> bool {
    match scope {
        Some(workspace) => retained_workspace_marker(observed, workspace),
        None => false,
    }
}

/// A purge receipt binds both the slot and exact operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_slot_purge_rule(receipt, operation@, scope, result)))]
pub fn indexed_slot_purge_matches(
    receipt: (&[u8], &str),
    operation: &[u8],
    scope: Option<&str>,
) -> bool {
    exact_bytes(receipt.0, operation) && retained_workspace_marker(scope, receipt.1)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspacePublication {
    Bootstrap,
    Initialize,
    Ignore,
}

/// Consider only completed publications from the two Workspace-producing actions.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_workspace_publication_rule(action@, outcome, result)))]
pub fn retained_workspace_publication(
    action: &[u8],
    outcome: Option<&str>,
) -> WorkspacePublication {
    if retained_workspace_marker(outcome, "completed") {
        if exact_bytes(action, b"bootstrap") {
            return WorkspacePublication::Bootstrap;
        }
        if exact_bytes(action, b"initialize_workspace") {
            return WorkspacePublication::Initialize;
        }
    }
    WorkspacePublication::Ignore
}

/// A retained publication supplies a path only for its exact Workspace and a safe single component.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_workspace_path_candidate_rule(stored@, workspace@, name, result)))]
pub fn retained_workspace_path_candidate(stored: &[u8], workspace: &[u8], name: &[u8]) -> bool {
    exact_bytes(stored, workspace) && safe_component(name)
}

/// Require the exact textual digest of the observed source.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_source_digest_rule(computed@, stored@, result)))]
pub fn retained_source_digest_matches(computed: &[u8], stored: &[u8]) -> bool {
    exact_bytes(computed, stored)
}
