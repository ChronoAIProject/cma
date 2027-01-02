//! Plain plans for the document transaction adapters.

use super::{commit_action, generation_flag, grant_retry, CommitAction, CommitState, DocumentError, UncertainCommit};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("mongo_write_spec.rs");

/// Rule — The first transaction attempt and at most four retries are permitted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_attempts_result(result)))]
pub fn document_attempts() -> [u32; 5] {
    [0, 1, 2, 3, 4]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteFailure {
    Driver { confirmed_retry: bool },
    Domain(DocumentError),
}

/// Rule — Only a confirmed retryable driver failure permits another transaction.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures write_failure_result(failure, result)))]
pub fn write_failure(failure: WriteFailure) -> Result<(), DocumentError> {
    match failure {
        WriteFailure::Driver {
            confirmed_retry: true,
        } => Ok(()),
        WriteFailure::Driver {
            confirmed_retry: false,
        } => Err(DocumentError::Unavailable),
        WriteFailure::Domain(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentWriteAction {
    Commit,
    AbortAndReturn(Result<bool, DocumentError>),
    AbortAndRetry,
}

/// Rule — Commit only an applied write. Abort on a miss or error and preserve its exact result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_write_action_result(staged, result)))]
pub fn document_write_action(staged: Result<bool, WriteFailure>) -> DocumentWriteAction {
    match staged {
        Ok(true) => DocumentWriteAction::Commit,
        Ok(false) => DocumentWriteAction::AbortAndReturn(Ok(false)),
        Err(failure) => match write_failure(failure) {
            Ok(()) => DocumentWriteAction::AbortAndRetry,
            Err(error) => DocumentWriteAction::AbortAndReturn(Err(error)),
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DocumentCas<'a> {
    pub document: &'a str,
    pub owner: &'a str,
    pub expected_revision: i64,
}

/// Rule — A CAS selects exactly the named document, owner and prior revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_cas_result(document, owner, expected_revision, result)))]
pub fn document_cas<'a>(
    document: &'a str,
    owner: &'a str,
    expected_revision: i64,
) -> DocumentCas<'a> {
    DocumentCas {
        document,
        owner,
        expected_revision,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnerFence<'a> {
    pub owner_hash: &'a str,
    pub schema: Option<i64>,
    pub expected_fence: Option<i64>,
    pub increment: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerFenceGuard {
    Deletion(i64),
    Publication,
    Settlement,
}

/// Rule — Increase the exact owner's fence by one under the operation's existing predicate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_fence_result(owner_hash, guard, result)))]
pub fn owner_fence(owner_hash: &str, guard: OwnerFenceGuard) -> OwnerFence<'_> {
    let (schema, expected_fence) = match guard {
        OwnerFenceGuard::Deletion(fence) => (None, Some(fence)),
        OwnerFenceGuard::Publication => (Some(1), None),
        OwnerFenceGuard::Settlement => (None, None),
    };
    OwnerFence {
        owner_hash,
        schema,
        expected_fence,
        increment: 1,
    }
}

/// Rule — An audit is a tombstone only at the persisted 64-bit tombstone version.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const TOMBSTONE_VERSION: i64 = 2;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures tombstone_version_result(version, result)))]
pub fn tombstone_version(version: Option<i64>) -> bool {
    match version {
        Some(value) => value == TOMBSTONE_VERSION,
        None => false,
    }
}

/// Rule — A namespace already recorded in the ledger requires binding.
/// Otherwise the stored generation flag decides and an invalid flag is an error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_binding_result(namespace, flag_present, flag, result)))]
pub fn publication_binding(
    namespace: bool,
    flag_present: bool,
    flag: Option<bool>,
) -> Result<bool, DocumentError> {
    if namespace {
        Ok(true)
    } else {
        generation_flag(flag_present, flag)
    }
}

/// Rule — A fenced publication cannot insert a missing legacy source marker.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures missing_source_marker_result(fenced, result)))]
pub fn missing_source_marker(fenced: bool) -> Result<(), DocumentError> {
    if fenced {
        Err(DocumentError::Corrupt)
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct GrantWrite<'a> {
    pub document: DocumentCas<'a>,
    pub recipient: &'a str,
}

/// Rule — Fence the exact recipient and compare the owner and revision of the original Document.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_selector_result(metadata, revision, recipient, result)))]
pub fn grant_selector<'a>(
    metadata: &'a super::DocumentView,
    revision: u64,
    recipient: &'a str,
) -> Result<GrantWrite<'a>, DocumentError> {
    let revision = super::mongo_records::bson_revision(revision)?;
    Ok(GrantWrite {
        document: document_cas(
            metadata.id.as_str(),
            metadata.owner_subject.as_str(),
            revision,
        ),
        recipient,
    })
}

/// Rule — A ledger write needs a ready activation before any owner mutation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ready_ledger_result(ready, result)))]
pub fn ready_ledger(ready: bool) -> Result<(), DocumentError> {
    if ready {
        Ok(())
    } else {
        Err(DocumentError::Unavailable)
    }
}

/// Rule — Convert an admitted signed revision with exactly the existing deletion refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_obligation_revision_result(revision, result)))]
pub fn deletion_obligation_revision(revision: u64) -> Result<i64, DocumentError> {
    super::deletion_revision_bound(revision)?;
    let signed_revision = revision as i64;
    Ok(signed_revision)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MarkerWrite<T> {
    Keep,
    Publish(T),
    InsertLegacy,
}

/// Rule — Preserve only the exact unfenced legacy marker. Other present rows must
/// go through the current authority decoder, and a fenced publish needs a row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_marker_write_result(row, fenced, result)))]
pub fn publication_marker_write<T>(
    row: Option<(T, bool)>,
    fenced: bool,
) -> Result<MarkerWrite<T>, DocumentError> {
    match row {
        Some((row, exact)) if !super::legacy_marker(exact, fenced) => Ok(MarkerWrite::Publish(row)),
        Some(_) => Ok(MarkerWrite::Keep),
        None => {
            missing_source_marker(fenced)?;
            Ok(MarkerWrite::InsertLegacy)
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DeletionAttempts;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct GrantAttempts;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SourceCommitAttempts;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DocumentAttemptPlan<Operation> {
    attempts: [u32; 5],
    exhausted: DocumentError,
    _operation: Operation,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl<Operation> DocumentAttemptPlan<Operation> {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_attempt_schedule_result(self, result)))]
    pub fn attempts(&self) -> [u32; 5] {
        self.attempts
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_attempt_exhaustion_result(self, result)))]
    pub fn exhausted(&self) -> DocumentError {
        self.exhausted
    }
}

/// Rule — Deletion retries at most four times and returns Unavailable after exhaustion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_attempt_plan_result(result)))]
pub fn deletion_attempt_plan() -> DocumentAttemptPlan<DeletionAttempts> {
    DocumentAttemptPlan {
        attempts: document_attempts(),
        exhausted: DocumentError::Unavailable,
        _operation: DeletionAttempts,
    }
}

/// Rule — A grant retries at most four times and returns Conflict after exhaustion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_attempt_plan_result(result)))]
pub fn grant_attempt_plan() -> DocumentAttemptPlan<GrantAttempts> {
    DocumentAttemptPlan {
        attempts: document_attempts(),
        exhausted: DocumentError::Conflict,
        _operation: GrantAttempts,
    }
}

/// Rule — Source publication retries at most four times and returns Unavailable after exhaustion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures source_commit_attempt_plan_result(result)))]
pub fn source_commit_attempt_plan() -> DocumentAttemptPlan<SourceCommitAttempts> {
    DocumentAttemptPlan {
        attempts: document_attempts(),
        exhausted: DocumentError::Unavailable,
        _operation: SourceCommitAttempts,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GrantCommitFailure {
    pub unknown: bool,
    pub transient: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl DocumentAttemptPlan<DeletionAttempts> {
    /// Rule — Fence the same owner revision that this deletion read.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_owner_fence_result(owner, observed_fence, result)))]
    pub fn deletion_owner_fence<'a>(&self, owner: &'a str, observed_fence: i64) -> OwnerFence<'a> {
        owner_fence(owner, OwnerFenceGuard::Deletion(observed_fence))
    }

    /// Rule — Reconcile an uncertain deletion with the tombstone and obligation snapshot.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_commit_result(state, result)))]
    pub fn deletion_commit(&self, state: CommitState) -> Result<CommitAction<bool>, DocumentError> {
        commit_action(state, UncertainCommit::Reconcile, true)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl DocumentAttemptPlan<GrantAttempts> {
    /// Rule — Return the committed grant. Only a confirmed transient commit failure retries.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_commit_result(failure, result)))]
    pub fn grant_commit(
        &self,
        failure: Option<GrantCommitFailure>,
    ) -> Result<Option<bool>, DocumentError> {
        match failure {
            None => Ok(Some(true)),
            Some(failure) => {
                grant_retry(failure.unknown, failure.transient)?;
                Ok(None)
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl DocumentAttemptPlan<SourceCommitAttempts> {
    /// Rule — Source publication may fence only a schema-one owner row.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_owner_fence_result(owner, result)))]
    pub fn publication_owner_fence<'a>(&self, owner: &'a str) -> OwnerFence<'a> {
        owner_fence(owner, OwnerFenceGuard::Publication)
    }

    /// Rule — Reconcile an uncertain source publication with the immutable source and receipt.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures source_commit_outcome_result(state, result)))]
    pub fn source_commit_outcome(&self, state: CommitState) -> Result<CommitAction<bool>, DocumentError> {
        commit_action(state, UncertainCommit::Reconcile, true)
    }
}

/// Rule — Admit the complete decoded audit pair only if every persisted BSON field round trips.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures tombstone_audit_result(pair, exact_bson, result)))]
pub fn tombstone_audit<T, U>(
    pair: (T, U),
    exact_bson: bool,
) -> Result<Option<(T, U)>, DocumentError> {
    if exact_bson {
        Ok(Some(pair))
    } else {
        Err(DocumentError::Corrupt)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct DeletionWrite(bool);

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl DeletionWrite {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_written_result(self, result)))]
    pub fn applied(self) -> bool {
        self.0
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct DeletionLookup<'a>(DocumentCas<'a>);

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl<'a> DeletionLookup<'a> {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_lookup_selection_result(*self, result)))]
    pub fn selector(&self) -> DocumentCas<'a> {
        self.0
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct DeletionReplacement<'a>(DocumentCas<'a>);

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl<'a> DeletionReplacement<'a> {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_replacement_selection_result(*self, result)))]
    pub fn selector(&self) -> DocumentCas<'a> {
        self.0
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct DeletionObligation(());

/// Rule — Without the exact owner match, abort before looking up the live revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_after_owner_result(matched, id, owner, revision, result)))]
pub fn deletion_after_owner<'a>(
    matched: u64,
    id: &'a str,
    owner: &'a str,
    revision: u64,
) -> Result<DeletionLookup<'a>, DocumentError> {
    if matched != 1 {
        return Err(DocumentError::Conflict);
    }
    let revision = super::mongo_records::bson_revision(revision)?;
    Ok(DeletionLookup(document_cas(id, owner, revision)))
}

/// Rule — A missing live revision ends the transaction as a miss, without replacing or inserting.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_after_lookup_result(lookup, live, result)))]
pub fn deletion_after_lookup<'a, T>(
    lookup: DeletionLookup<'a>,
    live: Option<T>,
) -> Result<(DeletionReplacement<'a>, T), DeletionWrite> {
    match live {
        None => Err(DeletionWrite(false)),
        Some(row) => Ok((DeletionReplacement(lookup.0), row)),
    }
}

/// Rule — A losing replacement ends as a miss. An applied replacement requires the obligation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_after_replacement_result(matched, result)))]
pub fn deletion_after_replacement(
    _replacement: DeletionReplacement<'_>,
    matched: u64,
) -> Result<DeletionObligation, DeletionWrite> {
    if matched == 0 {
        Err(DeletionWrite(false))
    } else {
        Ok(DeletionObligation(()))
    }
}

/// Rule — The transaction may commit only after the required obligation insert succeeds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_after_insert_result(inserted, result)))]
pub fn deletion_after_insert<E>(
    _obligation: DeletionObligation,
    inserted: Result<(), E>,
) -> Result<DeletionWrite, E> {
    inserted?;
    Ok(DeletionWrite(true))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct GrantReplacement<'a>(DocumentCas<'a>);

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl<'a> GrantReplacement<'a> {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_replacement_selection_result(*self, result)))]
    pub fn selector(&self) -> DocumentCas<'a> {
        self.0
    }
}

/// Rule — Only the admitted recipient fence permits the replacement of the selected revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_recipient_write_result(plan, erasing, result)))]
pub fn grant_recipient_write<'a>(
    plan: DocumentCas<'a>,
    erasing: bool,
) -> Result<GrantReplacement<'a>, DocumentError> {
    if erasing {
        Err(DocumentError::ShareRecipientUnavailable)
    } else {
        Ok(GrantReplacement(plan))
    }
}

/// Rule — An admitted grant is applied only when the exact revision replacement matches once.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_replacement_result(matched, result)))]
pub fn grant_replacement(
    _permit: GrantReplacement<'_>,
    matched: u64,
) -> bool {
    matched == 1
}

/// Rule — Publication requires a configured namespace when a namespace or generation
/// flag in the ledger requires binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_namespace_result(installed, flag_present, stored, namespace, result)))]
pub fn publication_namespace(
    installed: bool,
    flag_present: bool,
    stored: Option<bool>,
    namespace: Option<&str>,
) -> Result<Option<&str>, DocumentError> {
    if publication_binding(installed, flag_present, stored)? {
        Ok(Some(namespace.ok_or(DocumentError::Unavailable)?))
    } else {
        Ok(None)
    }
}
