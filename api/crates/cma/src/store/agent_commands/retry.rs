//! Give competing command admissions time to commit without extending authority.
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use crate::store::credit_admission_rules::{command_credit_preflight, command_credit_preflight_read};
use crate::store::transaction_terminal::{GuardedSession, GuardedTerminal as _};
use cma_core_store::credit_standing::CreditPreflight;
use layer2_core::sandbox::agent_io::{
    current_outer_completion_needs_fallback, current_outer_operation_completion,
    CommandLedgerError, CommandReservation, CommandReservationResult, OuterOperationCompletion,
};
use layer2_core::OperationClaim;
use mongodb::bson::{doc, spec::BinarySubtype, Binary, Bson, DateTime, Document};
use mongodb::error::{Error, UNKNOWN_TRANSACTION_COMMIT_RESULT};
use mongodb::options::{InsertOneModel, ReadConcern, UpdateOneModel, WriteModel};
use mongodb::{ClientSession, Namespace};

use super::super::member_write_diagnostics::driver_code;
use super::super::sandbox_mongo::{
    abort_with_acknowledgment, commit_transaction, is_confirmed_body_retry, is_duplicate_key,
    start_read_first_transaction, start_transaction, CommitOutcome, MongoSandboxStore,
    DOCUMENT_SCHEMA_VERSION, TRANSACTION_ATTEMPTS,
};
use super::{credit_command_kind::command_kind_for_credit, reserve, ApplyError};

use tokio::time::Instant;

/// Exact `_id` BSON layout matching `cma/src/store/operation.rs::id_bson`.
pub(super) fn claim_id_bson(claim: &OperationClaim) -> Bson {
    Bson::Document(doc! {
        "subject": claim.subject().as_str(),
        "operation": claim.operation(),
        "key": claim.key(),
    })
}

/// Completed `operation_claims` document matching `operation.rs` bit-for-bit.
pub(super) fn completed_claim_document(
    claim: &OperationClaim,
    outcome: Vec<u8>,
) -> Result<Document, CommandLedgerError> {
    let expires_at = SystemTime::now()
        .checked_add(claim.outcome_retention())
        .ok_or(CommandLedgerError::Corrupt)?;
    Ok(doc! {
        "_id": claim_id_bson(claim),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "claim_id": claim.claim_id(),
        "fingerprint": Binary {
            subtype: BinarySubtype::Generic,
            bytes: claim.fingerprint().to_vec(),
        },
        "outcome": Binary {
            subtype: BinarySubtype::Generic,
            bytes: outcome,
        },
        "lease_expires_at": DateTime::from_system_time(claim.lease_expires_at()),
        "recovery_required": false,
        "expires_at": DateTime::from_system_time(expires_at),
    })
}

pub(super) enum OperationClaimWrite {
    Update {
        completion: Arc<OuterOperationCompletion>,
        filter: Document,
        update: Document,
    },
    Insert {
        completion: Arc<OuterOperationCompletion>,
        document: Document,
    },
}

impl OperationClaimWrite {
    pub(super) fn from_reservation(
        key_sha256: &str,
        command_doc: &Document,
    ) -> Result<Option<Self>, ApplyError> {
        let Some(completion) = current_outer_operation_completion(key_sha256) else {
            return Ok(None);
        };
        if command_doc.get_str("status").ok() == Some(super::records::PENDING_STARTUP) {
            if completion.is_fresh_insert() {
                completion.mark_fallback();
                return Err(CommandLedgerError::Conflict.into());
            }
            return Ok(None);
        }
        if completion.is_fresh_insert() {
            let Ok(document) =
                completed_claim_document(completion.claim(), completion.outcome().to_vec())
            else {
                completion.mark_fallback();
                return Err(CommandLedgerError::Conflict.into());
            };
            return Ok(Some(Self::Insert {
                completion,
                document,
            }));
        }
        let Ok((filter, update)) = crate::store::operation::completion_update(
            completion.claim(),
            completion.outcome().to_vec(),
        ) else {
            return Ok(None);
        };
        Ok(Some(Self::Update {
            completion,
            filter,
            update,
        }))
    }

    pub(super) fn completion(&self) -> &Arc<OuterOperationCompletion> {
        match self {
            Self::Update { completion, .. } | Self::Insert { completion, .. } => completion,
        }
    }

    pub(super) fn is_insert(&self) -> bool {
        matches!(self, Self::Insert { .. })
    }

    pub(super) fn write_model(&self, db: &str) -> WriteModel {
        let namespace = Namespace::new(db, crate::store::operation::OPERATIONS);
        match self {
            Self::Update { filter, update, .. } => UpdateOneModel::builder()
                .namespace(namespace)
                .filter(filter.clone())
                .update(update.clone())
                .build()
                .into(),
            Self::Insert { document, .. } => InsertOneModel::builder()
                .namespace(namespace)
                .document(document.clone())
                .build()
                .into(),
        }
    }

    pub(super) fn mark_duplicate_fallback(&self, error: &Error) -> bool {
        let Self::Insert { completion, .. } = self else {
            return false;
        };
        if !error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT) && is_duplicate_key(error) {
            completion.mark_fallback();
            return true;
        }
        false
    }

    pub(super) async fn apply_sequential(
        &self,
        store: &MongoSandboxStore,
        session: &mut ClientSession,
    ) -> Result<bool, ApplyError> {
        let collection = store
            .client
            .database(&store.agents.namespace().db)
            .collection::<Document>(crate::store::operation::OPERATIONS);
        match self {
            Self::Update { filter, update, .. } => {
                let result = collection
                    .update_one(filter.clone(), update.clone())
                    .session(session)
                    .await?;
                Ok(result.matched_count == 1)
            }
            Self::Insert { document, .. } => {
                if let Err(error) = collection
                    .insert_one(document.clone())
                    .session(session)
                    .await
                {
                    if self.mark_duplicate_fallback(&error) {
                        return Err(CommandLedgerError::Conflict.into());
                    }
                    return Err(error.into());
                }
                Ok(true)
            }
        }
    }
}

pub(super) struct CommandAdmissionRetries {
    deadline: Instant,
    attempt: u32,
}

impl CommandAdmissionRetries {
    pub(super) fn new(authority_deadline: Option<Instant>) -> Self {
        Self::with_deadline(authority_deadline, None)
    }

    pub(super) fn deadline(&self) -> Instant {
        self.deadline
    }

    pub(super) fn with_deadline(
        authority_deadline: Option<Instant>,
        retry_deadline: Option<Instant>,
    ) -> Self {
        let ceiling = Instant::now() + Duration::from_secs(5);
        let budget = retry_deadline.map_or(ceiling, |deadline| deadline.min(ceiling));
        Self {
            deadline: authority_deadline.map_or(budget, |deadline| deadline.min(budget)),
            attempt: 0,
        }
    }

    // Wait only between complete, retryable attempts. Never cancel an active
    // transaction or interrupt ambiguous-commit handling to enforce this budget.
    pub(super) async fn next(&mut self) -> bool {
        let now = Instant::now();
        if now >= self.deadline {
            return false;
        }
        if self.attempt == 0 {
            self.attempt = 1;
            return true;
        }
        let backoff = 5_u64 << (self.attempt - 1).min(4);
        let delay = Duration::from_millis(backoff).min(self.deadline - now);
        tokio::time::sleep(delay).await;
        self.attempt = self.attempt.saturating_add(1);
        Instant::now() < self.deadline
    }
}

// formal: blocked — Read the original receipt and Sandbox credit preflight. | MongoDB and credit standing reads | command_credit_preflight selects the reads and command_credit_preflight_read preserves the successful optional result or stops admission. | store::sandbox_mongo_integration_tests::command_ledger_tests::admission_tests::failed_credit_preflight_does_not_fall_back_to_cached_admission
pub(super) async fn credit_preflight(
    store: &MongoSandboxStore,
    request: &CommandReservation,
) -> Result<Option<CreditPreflight>, CommandLedgerError> {
    if store.credit_standing().is_none() {
        return Ok(None);
    }
    let kind = command_kind_for_credit(&request.envelope.command);
    if !command_credit_preflight::<Document, Error>(kind, None) {
        return Ok(None);
    }
    // A known receipt cannot need NyxID. This read only avoids external I/O.
    // The reservation transaction still qualifies replay and any fresh write.
    let receipt = store
        .agent_commands
        .find_one(doc! { "scope": request.scope(), "key_sha256": &request.key_sha256 })
        .projection(doc! { "_id": 1 })
        .await;
    if !command_credit_preflight(kind, Some(receipt)) {
        return Ok(None);
    }
    let observed = store
        .credit_preflight_for_sandbox(&request.parent.sandbox_id)
        .await;
    command_credit_preflight_read(observed).map_err(|()| CommandLedgerError::Unavailable)
}

pub(super) async fn reserve_command(
    store: &MongoSandboxStore,
    request: &CommandReservation,
    guard: reserve::ReservationGuard<'_>,
) -> Result<CommandReservationResult, CommandLedgerError> {
    let credit = credit_preflight(store, request).await?;
    let mut retries = CommandAdmissionRetries::new(request.authority_deadline);
    let mut transient_abort = false;
    while retries.next().await {
        request.require_current_authority()?;
        let mut session = store
            .client
            .start_session()
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        let read_first = request.binding.is_none();
        if read_first {
            start_read_first_transaction(&mut session)
                .await
                .map_err(|_| CommandLedgerError::Unavailable)?;
        } else {
            start_transaction(&mut session)
                .await
                .map_err(|_| CommandLedgerError::Unavailable)?;
        }
        // Without a separate barrier command, a cancelled first read can still
        // open the server transaction before the driver marks it started.
        let mut session = GuardedSession::new(session, read_first);
        let reservation =
            reserve::apply_guarded(store, request, guard, credit.as_ref(), &mut session).await;
        let result = match reservation {
            Ok((result, _)) => result,
            Err(ApplyError::Domain(error)) => {
                if current_outer_completion_needs_fallback(&request.key_sha256) {
                    let _ = session.abort_guarded().await;
                    session.disarm();
                    return Err(CommandLedgerError::Conflict);
                }
                if error == CommandLedgerError::Conflict
                    && request.binding.is_none()
                    && request.envelope.continuation.is_none()
                {
                    let aborted = abort_with_acknowledgment(&mut session).await;
                    session.disarm();
                    aborted.map_err(|_| CommandLedgerError::Unavailable)?;
                    tracing::info!(agent_hash = %request.admission_agent_hash(),
                        transaction_disposition = "precommit_abort_acknowledged",
                        "Command admission transaction refused");
                    return Err(CommandLedgerError::KnownAborted);
                }
                let _ = session.abort_guarded().await;
                session.disarm();
                return Err(error);
            }
            Err(ApplyError::Driver(error)) => {
                let _ = session.abort_guarded().await;
                session.disarm();
                if is_confirmed_body_retry(&error) {
                    if is_duplicate_key(&error)
                        && store.response_identity_conflicts(request).await?
                    {
                        tracing::info!(agent_hash = %request.admission_agent_hash(),
                            condition = "response_id_exists", "Command admission identity refused");
                        return Err(CommandLedgerError::Conflict);
                    }
                    transient_abort = true;
                    tracing::info!(agent_hash = %request.admission_agent_hash(),
                        driver_code = driver_code(&error),
                        transaction_disposition = "body_retry",
                        "Command admission transaction refused");
                    continue;
                }
                return Err(CommandLedgerError::Unavailable);
            }
        };
        if let Err(error) = request.require_current_authority() {
            let _ = session.abort_guarded().await;
            session.disarm();
            return Err(error);
        }
        let mut session = session.disarm();
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => {
                let (command, disposition) = match &result {
                    CommandReservationResult::Created(command) => (command, "admitted"),
                    CommandReservationResult::Existing(command) => (command, "replay"),
                };
                tracing::debug!(
                    agent_hash = %request.admission_agent_hash(),
                    command_id = %command.receipt.envelope.command_id,
                    response_id = ?command.receipt.response_id,
                    fingerprint = %command.receipt.envelope.request_fingerprint,
                    admitted_at = %command.receipt.admitted_at,
                    command_order = command.receipt.agent_order,
                    disposition,
                    status = ?command.status,
                    "Confirmed command receipt"
                );
                return Ok(result);
            }
            CommitOutcome::Retry(error) => {
                clear_outer_sealed(&request.key_sha256);
                transient_abort = true;
                tracing::info!(agent_hash = %request.admission_agent_hash(),
                    driver_code = driver_code(&error),
                    transaction_disposition = "commit_retry",
                    "Command admission transaction refused");
                continue;
            }
            // Nothing has executed. Never acknowledge an unconfirmed
            // reservation or discard its permanent idempotency identity.
            outcome @ (CommitOutcome::Unknown(_) | CommitOutcome::Failed(_)) => {
                if matches!(outcome, CommitOutcome::Unknown(_))
                    && confirm_folded_claim_commit(store, request, &result, retries.deadline())
                        .await
                {
                    return Ok(result);
                }
                clear_outer_sealed(&request.key_sha256);
                tracing::info!(agent_hash = %request.admission_agent_hash(),
                    transaction_disposition = if matches!(outcome, CommitOutcome::Unknown(_)) {
                        "commit_unknown"
                    } else {
                        "commit_failed"
                    },
                    "Command admission transaction refused");
                return Err(CommandLedgerError::Unavailable);
            }
        }
    }
    Err(
        if transient_abort
            && request.binding.is_none()
            && request.envelope.continuation.is_none()
            && matches!(
                request.envelope.command,
                layer2_core::sandbox::agent_io::AgentCommand::Message { .. }
            )
        {
            CommandLedgerError::Unavailable
        } else {
            CommandLedgerError::Conflict
        },
    )
}

fn clear_outer_sealed(key_sha256: &str) {
    if let Some(completion) = current_outer_operation_completion(key_sha256) {
        completion.clear_sealed();
    }
}

async fn confirm_folded_claim_commit(
    store: &MongoSandboxStore,
    request: &CommandReservation,
    result: &CommandReservationResult,
    deadline: Instant,
) -> bool {
    if !matches!(result, CommandReservationResult::Created(_)) {
        return false;
    }
    let Some(completion) = current_outer_operation_completion(&request.key_sha256)
        .filter(|completion| completion.is_fresh_insert() && completion.is_sealed())
    else {
        return false;
    };
    confirm_claim_commit(store, completion.claim(), deadline).await
}

pub(super) async fn confirm_claim_commit(
    store: &MongoSandboxStore,
    claim: &OperationClaim,
    deadline: Instant,
) -> bool {
    let filter = doc! {
        "_id": claim_id_bson(claim),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "claim_id": claim.claim_id(),
        "outcome": { "$type": "binData" },
    };
    let collection = store
        .client
        .database(&store.agents.namespace().db)
        .collection::<Document>(crate::store::operation::OPERATIONS);
    for attempt in 0..TRANSACTION_ATTEMPTS {
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        if attempt > 0 {
            let delay = Duration::from_millis(10_u64 << (attempt - 1).min(3)).min(deadline - now);
            tokio::time::sleep(delay).await;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return false;
        }
        match tokio::time::timeout(
            remaining,
            collection
                .find_one(filter.clone())
                .read_concern(ReadConcern::majority()),
        )
        .await
        {
            Ok(Ok(Some(_))) => return true,
            Ok(Ok(None)) => {}
            Ok(Err(_)) | Err(_) => return false,
        }
    }
    false
}

#[cfg(test)]
mod claim_document_tests {
    use super::*;
    use layer2_core::SubjectId;

    #[test]
    fn completed_claim_document_matches_operation_store_schema() {
        let claim = OperationClaim::new(
            SubjectId::new("user-a"),
            "agent:input:agt_1",
            "idem-1",
            [0xAB; 32],
            SystemTime::now() + Duration::from_secs(120),
            Duration::from_secs(86_400),
        );
        let outcome = br#"{"status":202,"headers":[],"body":[]}"#.to_vec();
        let doc = completed_claim_document(&claim, outcome.clone()).unwrap();
        let id = doc.get_document("_id").unwrap();
        let keys: Vec<&str> = id.keys().map(String::as_str).collect();
        assert_eq!(keys, ["subject", "operation", "key"]);
        assert_eq!(id.get_str("subject").unwrap(), "user-a");
        assert_eq!(id.get_str("operation").unwrap(), "agent:input:agt_1");
        assert_eq!(id.get_str("key").unwrap(), "idem-1");
        assert_eq!(
            doc.get_i64("document_schema_version").unwrap(),
            DOCUMENT_SCHEMA_VERSION
        );
        assert_eq!(doc.get_str("claim_id").unwrap(), claim.claim_id());
        assert_eq!(doc.get_binary_generic("fingerprint").unwrap(), &[0xAB; 32]);
        assert_eq!(
            doc.get_binary_generic("outcome").unwrap(),
            outcome.as_slice()
        );
        assert!(!doc.get_bool("recovery_required").unwrap());
        assert!(doc.get_datetime("lease_expires_at").is_ok());
        assert!(doc.get_datetime("expires_at").is_ok());
    }
}
