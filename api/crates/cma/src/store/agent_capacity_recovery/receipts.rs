//! Verify recovery carriers against immutable publications and retained source.
//! A missing carrier/receipt never establishes a known-aborted transaction.
use cma_core_store::agent_capacity_recovery::{
    current_result::{
        current_result_action, current_result_publication_matches, CurrentResultAction,
        ResultPosition,
    },
    receipt_binding::{recovery_digest_kept, recovery_receipt_bound, RecoveryBinding},
    receipt_read::{
        recovery_publication_row, recovery_receipt_event, recovery_receipt_request_matches,
        recovery_receipt_step, ReceiptReadFailure, ReceiptRequest,
    },
    result_rules::{recovery_identity_matches, RecoveryIdentity},
    source_receipt::{source_head, source_predecessor},
};
use cma_core_store::agent_log_segments::writer_reconcile::rules::ReceiptHead;
use cma_core_store::agent_log_storage::{
    publication_admission::fingerprint, rollout_slots::rules::slot_fingerprint_matches,
};
use layer2_core::sandbox::{
    agent_capacity_recovery::state::RecoveryRequest, store::SandboxStoreError, Agent,
};
use mongodb::bson::{doc, spec::BinarySubtype, Binary};

use super::records::{self, publication_values, result_phase, StoredRecovery};
use crate::store::{
    agent_log_integrity::TransactionLogError,
    agent_log_segments::{
        capture::{self, CapturedFormat, CapturedLog},
        current_publication, incarnation,
        publication::{self, Publication, PublicationIdentity},
        transaction_scope::TransactionScope,
        Seal,
    },
    sandbox_mongo::MongoSandboxStore,
};

// formal: blocked — Use the original admission or exact step publication and select the retained completion event after source validation. | MongoDB driver | The core rules select the step, the request match and the event. The reads and their order stay outside the tool. | store::sandbox_mongo_integration_tests::agent_capacity_recovery_tests::composition::capacity_composition_accepts_and_settles_with_new_admission_disabled
pub(super) async fn read(
    store: &MongoSandboxStore,
    current: &Agent,
    request: &RecoveryRequest,
    scope: &mut TransactionScope<'_>,
) -> Result<Option<StoredRecovery>, TransactionLogError> {
    request
        .validate()
        .map_err(|_| SandboxStoreError::Conflict)?;
    let key = request.key().map_err(|_| SandboxStoreError::Conflict)?;
    let Some(stored) = records::read(store, &key, current, scope).await? else {
        return Ok(None);
    };
    if !recovery_receipt_request_matches(
        request_values(&stored.work.request),
        request_values(request),
    ) {
        return Err(SandboxStoreError::Conflict.into());
    }
    let admitted = publication(store, current, &key, scope).await?;
    let step = recovery_receipt_step(stored.work.revision);
    let latest = match step {
        None => admitted.clone(),
        Some(revision) => publication(store, current, &step_key(&key, revision), scope).await?,
    };
    verify_binding(current, &stored, &admitted, &latest)?;
    let captured = capture::capture_transaction(store.logs(), current, scope).await?;
    if captured.format() != CapturedFormat::Segmented {
        return Err(SandboxStoreError::Conflict.into());
    }
    require_source(store, &captured, &admitted, scope).await?;
    if step.is_some() {
        require_source(store, &captured, &latest, scope).await?;
    }
    let logs =
        match recovery_receipt_event(result_phase(stored.work.phase), stored.result.through_seq) {
            Some(sequence) => {
                capture::points_transaction(store.logs(), &captured, &[sequence], scope).await?
            }
            None => Vec::new(),
        };
    stored.result.require_logs(&stored.work, &logs)?;
    Ok(Some(stored))
}

// formal: no decision — Borrow the exact identity, failure sequence and time of the original request.
pub(super) fn request_values(request: &RecoveryRequest) -> ReceiptRequest<'_> {
    ReceiptRequest {
        identity: RecoveryIdentity {
            agent: request.agent_id.as_str(),
            key: &request.creation_key,
            fingerprint: &request.creation_fingerprint,
        },
        failure_sequence: request.failure_seq,
        requested_at: &request.requested_at,
    }
}

/// Call only with an original witness verified by `read` in this same scope.
/// A later Completed result needs positive current publication evidence; a
/// revision increase or matching incarnation alone never grants this proof.
// formal: blocked — Select retained Agent validation or current publication readback from the original coordinates. | MongoDB driver | Decided by current_result_action, slot_fingerprint_matches and current_result_publication_matches of the core store. | store::sandbox_mongo_integration_tests::agent_capacity_recovery_tests::composition::later_progress::capacity_later_service_requires_the_exact_sequence_only_publication
pub(super) async fn require_current_result(
    store: &MongoSandboxStore,
    current: &Agent,
    stored: &StoredRecovery,
    scope: &mut TransactionScope<'_>,
) -> Result<(), TransactionLogError> {
    let position = current_position(current);
    match current_result_action(
        retained_position(stored),
        position,
        result_phase(stored.work.phase),
    ) {
        CurrentResultAction::CheckRetainedAgent => {
            let computed = publication::result_digest(current)?;
            if !slot_fingerprint_matches(
                &fingerprint(&stored.result.agent_digest),
                &fingerprint(&computed),
            ) {
                return Err(SandboxStoreError::Conflict.into());
            }
            return Ok(());
        }
        CurrentResultAction::ReadCurrentPublication => {}
        CurrentResultAction::Refuse => return Err(SandboxStoreError::Conflict.into()),
    }
    let proof = current_publication::capture(store.logs(), current, scope).await?;
    let latest = proof.require_current(store.logs(), current, scope)?;
    if !current_result_publication_matches(position, latest.result_revision, latest.last_seq) {
        return Err(SandboxStoreError::Conflict.into());
    }
    Ok(())
}

// formal: blocked — Compare the observed Agent revision and log sequence with the retained position. | cross-crate state update | Decided by current_result_action of the core store. | store::agent_capacity_recovery::receipts::tests::capacity_recovery_original_receipt_survives_output_at_the_same_agent_revision
fn same_result_position(current: &Agent, stored: &StoredRecovery) -> bool {
    matches!(
        current_result_action(
            retained_position(stored),
            current_position(current),
            result_phase(stored.work.phase),
        ),
        CurrentResultAction::CheckRetainedAgent
    )
}

// formal: no decision — Project the observed Agent revision and log head.
fn current_position(current: &Agent) -> ResultPosition {
    ResultPosition {
        revision: current.revision,
        sequence: current.conversation.last_seq,
    }
}

// formal: no decision — Project the original recovery result coordinates.
fn retained_position(stored: &StoredRecovery) -> ResultPosition {
    ResultPosition {
        revision: stored.result.agent_revision,
        sequence: stored.result.through_seq,
    }
}

// formal: blocked — Apply the recovery publication source and continuity checks after verifying the original request and result. | cross-crate state update | Core Store proves recovery_receipt_bound, recovery_digest_kept and slot_fingerprint_matches, and recovery_identity_matches refuses before the incarnation is hashed. Layer 2 validates the work and the admission before them. | store::agent_capacity_recovery::receipts::tests::capacity_recovery_receipt_rejects_carrier_and_publication_tampering
fn verify_binding(
    current: &Agent,
    stored: &StoredRecovery,
    admitted: &Publication,
    latest: &Publication,
) -> Result<(), SandboxStoreError> {
    let work = &stored.work;
    work.validate().map_err(|_| SandboxStoreError::Conflict)?;
    let identity = work
        .admission_identity()
        .map_err(|_| SandboxStoreError::Conflict)?;
    admitted.matches_request(
        current,
        &PublicationIdentity {
            key: identity.key.clone(),
            fingerprint: Binary {
                subtype: BinarySubtype::Generic,
                bytes: identity.fingerprint.to_vec(),
            },
            appended_at: identity.appended_at,
        },
    )?;
    latest.validate()?;
    stored.result.require_publication(work, latest)?;
    let latest_key = match recovery_receipt_step(work.revision) {
        None => identity.key,
        Some(revision) => step_key(&identity.key, revision),
    };
    let agent = RecoveryIdentity {
        agent: current.id.as_str(),
        key: &current.creation_key,
        fingerprint: &current.creation_fingerprint,
    };
    let request = RecoveryIdentity {
        agent: &latest.agent_id,
        key: &work.request.creation_key,
        fingerprint: &work.request.creation_fingerprint,
    };
    // The incarnation is hashed only for the original Agent.
    if !recovery_identity_matches(agent, request) {
        return Err(SandboxStoreError::Conflict);
    }
    let bound = recovery_receipt_bound(&RecoveryBinding {
        agent,
        request,
        incarnation: (&latest.incarnation, &incarnation(current)),
        key: (&latest.publication_key, &latest_key),
        admitted: publication_values(admitted),
        latest: publication_values(latest),
        failure_seq: work.request.failure_seq,
        retained: retained_position(stored),
        current: current_position(current),
    });
    if !bound {
        return Err(SandboxStoreError::Conflict);
    }
    let kept = recovery_digest_kept(same_result_position(current, stored), || {
        let computed = publication::result_digest(current)?;
        Ok::<_, SandboxStoreError>(slot_fingerprint_matches(
            &fingerprint(&stored.result.agent_digest),
            &fingerprint(&computed),
        ))
    })?;
    if !kept {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

// formal: no decision — Format the original recovery publication key and numbered revision.
fn step_key(key: &str, revision: u64) -> String {
    format!("{key}:step:{revision}")
}

// formal: blocked — Decode a found receipt, preserve a driver error, and keep absence unresolved. | MongoDB driver | Decided by recovery_publication_row of the core store. | store::sandbox_mongo_integration_tests::agent_capacity_recovery_tests::composition::capacity_composition_accepts_and_settles_with_new_admission_disabled
async fn publication(
    store: &MongoSandboxStore,
    current: &Agent,
    key: &str,
    scope: &mut TransactionScope<'_>,
) -> Result<Publication, TransactionLogError> {
    let id = publication::identity(current.id.as_str(), &incarnation(current), key);
    let observed = scope
        .find_one(&store.segment_logs.publications, doc! {"_id": id})
        .await;
    let row = recovery_publication_row(observed).map_err(|error| match error {
        ReceiptReadFailure::Driver(error) => TransactionLogError::Driver(error),
        ReceiptReadFailure::Unresolved => SandboxStoreError::Unavailable(
            "capacity recovery publication outcome remains unresolved".into(),
        )
        .into(),
    })?;
    Ok(Publication::read(row)?)
}

// formal: blocked — Select the seal read and verify the addressed predecessor in the same transaction. | MongoDB driver | Decided by source_head and source_predecessor of the core store. | store::sandbox_mongo_integration_tests::agent_capacity_recovery_tests::segmented_admission::segmented_capacity_admission_publishes_successor_and_preserves_witness
async fn require_source(
    store: &MongoSandboxStore,
    captured: &CapturedLog,
    receipt: &Publication,
    scope: &mut TransactionScope<'_>,
) -> Result<(), TransactionLogError> {
    let head = captured.active_head();
    let ordinal = match source_head(receipt, head) {
        ReceiptHead::Invalid => return Err(SandboxStoreError::Conflict.into()),
        ReceiptHead::Current => return Ok(()),
        ReceiptHead::Predecessor(ordinal) => ordinal,
    };
    let id = Seal::identity(&head.agent_id, &head.incarnation, ordinal);
    let row = scope
        .find_one(&store.segment_logs.seals, doc! {"_id": id})
        .await
        .map_err(TransactionLogError::Driver)?
        .ok_or(SandboxStoreError::Conflict)?;
    let seal = Seal::read(row)?;
    if !source_predecessor(receipt, head, ordinal, &seal) {
        return Err(SandboxStoreError::Conflict.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
