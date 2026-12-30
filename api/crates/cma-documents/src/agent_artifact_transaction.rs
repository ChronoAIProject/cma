//! Domain choices for an Agent artifact publication transaction.

use crate::document_artifacts::DocumentError;
use crate::rules::{commit_action, CommitAction, CommitState, UncertainCommit};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_artifact_transaction_spec.rs");

/// Rule — The driver error from the publication body permits retry when classified as transient or duplicate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_publication_body_retry_result(transient, duplicate, result)))]
pub fn retry_artifact_publication_body(transient: bool, duplicate: bool) -> bool {
    transient || duplicate
}

/// Rule — Return the staged artifact after known commit, retry a known abort, and refuse uncertain or failed commits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_publication_commit_result(state, staged, result)))]
pub fn finish_artifact_publication<T>(
    state: CommitState,
    staged: T,
) -> Result<Option<T>, DocumentError> {
    match commit_action(state, UncertainCommit::Refuse, staged)? {
        CommitAction::Return(record) => Ok(Some(record)),
        CommitAction::Retry => Ok(None),
        CommitAction::Reconcile => Err(DocumentError::Unavailable),
    }
}
