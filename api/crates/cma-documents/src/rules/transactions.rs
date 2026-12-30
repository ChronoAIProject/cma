use super::DocumentError;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("transactions_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommitState {
    Committed,
    Retry,
    Unknown,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UncertainCommit {
    Reconcile,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CommitAction<T> {
    Return(T),
    Retry,
    Reconcile,
}

/// Rule — A known commit returns the staged outcome. Retry only when directed.
/// An uncertain commit requires reconciliation, where the transaction supports it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures commit_action_result(state, uncertain, staged, result)))]
pub fn commit_action<T>(
    state: CommitState,
    uncertain: UncertainCommit,
    staged: T,
) -> Result<CommitAction<T>, DocumentError> {
    match state {
        CommitState::Committed => Ok(CommitAction::Return(staged)),
        CommitState::Retry => Ok(CommitAction::Retry),
        CommitState::Unknown if matches!(uncertain, UncertainCommit::Reconcile) => {
            Ok(CommitAction::Reconcile)
        }
        CommitState::Unknown | CommitState::Failed => Err(DocumentError::Unavailable),
    }
}

/// Rule — A fenced authority transition may proceed only after exactly one row matches.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_replaced_result(matched, result)))]
pub fn authority_replaced(matched: u64) -> Result<(), DocumentError> {
    if matched == 1 {
        Ok(())
    } else {
        Err(DocumentError::Conflict)
    }
}

/// Rule — A publication metadata CAS that misses the live row has no effects to publish.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_cas_result(matched, result)))]
pub fn publication_cas(matched: u64) -> bool {
    matched != 0
}

/// Rule — A live deletion requires an owner row that still accounts for a document.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_slot_result(documents, result)))]
pub fn deletion_slot(documents: u64) -> Result<(), DocumentError> {
    if documents == 0 {
        Err(DocumentError::Corrupt)
    } else {
        Ok(())
    }
}

/// Rule — Persist generation writes only when enabled and the stored flag is false.
/// An unconfigured service does not decode or propagate a storage flag error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures enable_generations_result(enabled, stored, result)))]
pub fn enable_generations(
    enabled: bool,
    stored: Result<bool, DocumentError>,
) -> Result<bool, DocumentError> {
    if enabled {
        Ok(!stored?)
    } else {
        Ok(false)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettlementBinding<'a> {
    pub activation: &'a str,
    pub inventory: &'a str,
    pub namespace: &'a str,
    pub bound_at_millis: i64,
}

/// Rule — A claim may settle only against its exact installed quota and storage binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settlement_binding_result(current, claim, result)))]
pub fn settlement_binding(
    current: SettlementBinding<'_>,
    claim: SettlementBinding<'_>,
) -> Result<(), DocumentError> {
    if current.activation == claim.activation
        && current.inventory == claim.inventory
        && current.namespace == claim.namespace
        && current.bound_at_millis == claim.bound_at_millis
    {
        Ok(())
    } else {
        Err(DocumentError::Conflict)
    }
}

/// Rule — A planned document debit must delete exactly one record. Without that debit, there is no document deletion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_debit_result(planned, deleted, result)))]
pub fn document_debit(planned: i64, deleted: Option<u64>) -> Result<(), DocumentError> {
    match (planned, deleted) {
        (1, Some(1)) => Ok(()),
        (1, _) => Err(DocumentError::Corrupt),
        (_, None) => Ok(()),
        (_, Some(_)) => Err(DocumentError::Corrupt),
    }
}
