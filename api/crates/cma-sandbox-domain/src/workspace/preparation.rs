//! How the preparation of a Workspace is asked for, and how a failed one is repeated.
use cma_runtime_wire::workspace::{WorkspaceRequest, WorkspaceSource as RuntimeSource};

use super::ordinary::workspace_initial_preparation;
use crate::execution::ProvisioningExecution;
use crate::profiles::WorkspaceLocation;
use crate::status::WorkspaceStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("preparation_spec.rs");

/// The stored source of a Workspace. A snapshot also has the commit that was found in it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub enum SourceView<'a> {
    Snapshot {
        url: &'a str,
        reference: Option<&'a str>,
        found: Option<&'a str>,
    },
    PublicSnapshot {
        url: &'a str,
        commit: &'a str,
        found: Option<&'a str>,
    },
    Repository {
        url: &'a str,
        reference: Option<&'a str>,
    },
    Empty,
}

/// What the newest attempt of a repeated preparation proved about the source.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct AttemptEvidence<'a> {
    /// The commit in the final receipt, once there is one.
    pub completed: Option<Option<&'a str>>,
    /// The commit in the receipt of the initialization.
    pub initialized: Option<&'a str>,
}

/// A kept recovery beside the digest and the request that this Workspace gives now.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct KeptRecovery<'a> {
    pub kept_binding: &'a str,
    pub binding: &'a str,
    pub kept_request: &'a WorkspaceRequest,
    pub request: &'a WorkspaceRequest,
    pub attempts: usize,
}

/// The parts of a request that the stored Workspace decides.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestParts {
    pub source: RuntimeSource,
    pub clone_depth: u32,
    pub connection: Option<String>,
}

/// What a settlement writes into the newest attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttemptSettlement<'a> {
    /// The newest attempt belongs to another operation. Nothing is written.
    Other,
    /// The failure is written, or cleared after a success.
    Outcome,
    /// The failure is cleared and the commit of the snapshot is kept.
    Initialized(Option<&'a str>),
}

/// Whether both optional texts are the same.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same == (text(left) == text(right))))]
fn same_optional(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left == right,
        (None, None) => true,
        _ => false,
    }
}

/// Whether both stored optional texts are the same.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same == (stored_text(*left) == stored_text(*right))))]
fn same_stored(left: &Option<String>, right: &Option<String>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left.as_str() == right.as_str(),
        (None, None) => true,
        _ => false,
    }
}

/// Borrow a stored optional text.
#[cfg_attr(verus_keep_ghost, verus_spec(borrowed => ensures text(borrowed) == stored_text(*kept)))]
fn borrowed(kept: &Option<String>) -> Option<&str> {
    match kept {
        Some(kept) => Some(kept.as_str()),
        None => None,
    }
}

/// Own an optional text.
#[cfg_attr(verus_keep_ghost, verus_spec(owned => ensures stored_text(owned) == text(kept)))]
fn owned(kept: Option<&str>) -> Option<String> {
    match kept {
        Some(kept) => Some(kept.to_owned()),
        None => None,
    }
}

// Rule — The runtime gets the stored source with its address and its reference or commit. The commit that was found in a snapshot is not sent.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures runtime_source_rule(view, source)))]
pub fn runtime_source(view: SourceView<'_>) -> RuntimeSource {
    match view {
        SourceView::Snapshot { url, reference, .. } => RuntimeSource::RepositorySnapshot {
            url: url.to_owned(),
            reference: owned(reference),
        },
        SourceView::PublicSnapshot { url, commit, .. } => RuntimeSource::PublicRepositorySnapshot {
            url: url.to_owned(),
            commit: commit.to_owned(),
        },
        SourceView::Repository { url, reference } => RuntimeSource::Clone {
            url: url.to_owned(),
            reference: owned(reference),
        },
        SourceView::Empty => RuntimeSource::Init,
    }
}

// Rule — The digest covers the source as it was asked for, without the commit that was found in a snapshot.
#[cfg_attr(verus_keep_ghost, verus_spec(asked => ensures asked_source_rule(view, asked)))]
pub fn asked_source(view: SourceView<'_>) -> SourceView<'_> {
    match view {
        SourceView::Snapshot { url, reference, .. } => SourceView::Snapshot {
            url,
            reference,
            found: None,
        },
        SourceView::PublicSnapshot { url, commit, .. } => SourceView::PublicSnapshot {
            url,
            commit,
            found: None,
        },
        SourceView::Repository { .. } | SourceView::Empty => view,
    }
}

// Rule — A request needs the stored execution limits. It carries their clone depth, the source, and the connection of a private snapshot.
#[cfg_attr(verus_keep_ghost, verus_spec(parts => ensures request_parts_rule(execution, view, location, parts)))]
pub fn request_parts(
    execution: Option<ProvisioningExecution>,
    view: SourceView<'_>,
    location: &WorkspaceLocation,
) -> Option<RequestParts> {
    let execution = execution?;
    let connection = match location {
        WorkspaceLocation::RepositorySnapshot { connection_id, .. } => {
            owned(borrowed(connection_id))
        }
        _ => None,
    };
    Some(RequestParts {
        source: runtime_source(view),
        clone_depth: execution.clone_depth,
        connection,
    })
}

// Rule — Only a first preparation that can be asked for keeps a sample.
#[cfg_attr(verus_keep_ghost, verus_spec(parts => ensures observed_parts_rule(status, commit, recovery, execution, view, location, parts)))]
pub fn observed_parts<Recovery>(
    status: WorkspaceStatus,
    commit: Option<&str>,
    recovery: Option<&Recovery>,
    execution: Option<ProvisioningExecution>,
    view: SourceView<'_>,
    location: &WorkspaceLocation,
) -> Option<RequestParts> {
    if workspace_initial_preparation(status, commit, recovery) {
        request_parts(execution, view, location)
    } else {
        None
    }
}

// Rule — With a kept recovery, the commit of a snapshot is the one that its newest attempt proved. A finished attempt must have proved one. Other sources have no such commit.
#[cfg_attr(verus_keep_ghost, verus_spec(proved => ensures found_commit_rule(view, recovery, proved)))]
pub fn found_commit_is_proved(
    view: SourceView<'_>,
    recovery: Option<Option<AttemptEvidence<'_>>>,
) -> bool {
    let Some(newest) = recovery else {
        return true;
    };
    let found = match view {
        SourceView::Snapshot { found, .. } | SourceView::PublicSnapshot { found, .. } => found,
        SourceView::Repository { .. } | SourceView::Empty => return true,
    };
    match newest {
        Some(AttemptEvidence {
            completed: Some(completed),
            ..
        }) => found.is_some() && same_optional(found, completed),
        Some(AttemptEvidence { initialized, .. }) => same_optional(found, initialized),
        None => found.is_none(),
    }
}

// Rule — A kept recovery belongs to this Workspace: the same digest, the same request in every field, and 1 to 64 attempts. Without one there is nothing to refuse.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures prepare_recovery_kept_rule(recovery, kept)))]
pub fn recovery_is_kept(recovery: Option<KeptRecovery<'_>>) -> bool {
    match recovery {
        Some(kept) => {
            kept.kept_binding == kept.binding
                && same_request(kept.kept_request, kept.request)
                && 1 <= kept.attempts
                && kept.attempts <= 64
        }
        None => true,
    }
}

/// Whether two requests are the same in every field.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same == same_request_fields(*left, *right)))]
fn same_request(left: &WorkspaceRequest, right: &WorkspaceRequest) -> bool {
    left.operation_id.as_str() == right.operation_id.as_str()
        && left.request_sha256.as_str() == right.request_sha256.as_str()
        && left.workspace_id.as_str() == right.workspace_id.as_str()
        && left.name.as_str() == right.name.as_str()
        && same_source(&left.source, &right.source)
        && left.clone_depth == right.clone_depth
        && same_stored(
            &left.repository_connection_id,
            &right.repository_connection_id,
        )
}

/// Whether two sources are the same in every field.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same == same_source_fields(*left, *right)))]
fn same_source(left: &RuntimeSource, right: &RuntimeSource) -> bool {
    match (left, right) {
        (
            RuntimeSource::RepositorySnapshot {
                url: a,
                reference: x,
            },
            RuntimeSource::RepositorySnapshot {
                url: b,
                reference: y,
            },
        )
        | (
            RuntimeSource::Clone {
                url: a,
                reference: x,
            },
            RuntimeSource::Clone {
                url: b,
                reference: y,
            },
        ) => a.as_str() == b.as_str() && same_stored(x, y),
        (
            RuntimeSource::PublicRepositorySnapshot { url: a, commit: x },
            RuntimeSource::PublicRepositorySnapshot { url: b, commit: y },
        ) => a.as_str() == b.as_str() && x.as_str() == y.as_str(),
        (RuntimeSource::Init, RuntimeSource::Init) => true,
        _ => false,
    }
}

// Rule — Only the newest attempt of this operation is settled. A success of a snapshot also keeps the commit that was found.
#[cfg_attr(verus_keep_ghost, verus_spec(settlement => ensures attempt_settlement_rule(newest, operation, failed, view, settlement)))]
pub fn attempt_settlement<'a>(
    newest: Option<&str>,
    operation: &str,
    failed: bool,
    view: SourceView<'a>,
) -> AttemptSettlement<'a> {
    match newest {
        Some(newest) if newest == operation => {}
        _ => return AttemptSettlement::Other,
    }
    if failed {
        return AttemptSettlement::Outcome;
    }
    match view {
        SourceView::Snapshot { found, .. } | SourceView::PublicSnapshot { found, .. } => {
            AttemptSettlement::Initialized(found)
        }
        SourceView::Repository { .. } | SourceView::Empty => AttemptSettlement::Outcome,
    }
}
