//! Verify recovery carriers against immutable publications and retained source.
//! A missing carrier/receipt never establishes a known-aborted transaction.
use super::{
    current_result::{
        current_result_action, current_result_publication_matches, CurrentResultAction,
        ResultPosition,
    },
    receipt_binding::{recovery_digest_kept, recovery_receipt_bound, RecoveryBinding},
    receipt_read::{
        recovery_publication_row, recovery_receipt_event, recovery_receipt_request_matches,
        recovery_receipt_step, ReceiptReadFailure,
    },
    records::{self, publication_values, result_phase, StoredRecovery},
    result_rules::{recovery_identity_matches, RecoveryIdentity},
    source_receipt::{source_head, source_predecessor},
    worker::request_values,
};
use crate::{
    agent_log_segments::{
        capture::{self},
        current_publication::{self, rules::witness_source},
        incarnation,
        log_store::AgentLogs,
        publication::{self, Publication, PublicationIdentity},
        read_observation::ReadPort,
        transaction_scope::TransactionScope,
        writer_reconcile::rules::ReceiptHead,
        Head, Seal, TransactionLogError,
    },
    agent_log_storage::{
        publication_admission::fingerprint, rollout_slots::rules::slot_fingerprint_matches,
    },
    CoreStore,
};
use layer2_core::sandbox::{
    agent_capacity_recovery::state::RecoveryRequest, store::SandboxStoreError, Agent,
};
use mongodb::bson::{doc, spec::BinarySubtype, Binary};

// formal: core — Use the original admission or exact step publication and select the retained completion event after source validation. | MongoDB driver | Read the carrier, the publications and the captured source on the caller's transaction, in this order. Also decided by agent_capacity_recovery::receipt_read::recovery_receipt_request_matches, agent_capacity_recovery::receipt_read::recovery_receipt_event, agent_log_segments::current_publication::rules::witness_source. | agent_capacity_recovery::receipt_read::recovery_receipt_step
pub async fn read<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    core: &CoreStore,
    current: &Agent,
    request: &RecoveryRequest,
    scope: &mut TransactionScope<'_>,
) -> Result<Option<StoredRecovery>, TransactionLogError> {
    request
        .validate()
        .map_err(|_| SandboxStoreError::Conflict)?;
    let key = request.key().map_err(|_| SandboxStoreError::Conflict)?;
    let Some(stored) = records::read(core, &key, current, scope).await? else {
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
    let captured = capture::capture_transaction(store, current, scope).await?;
    if !witness_source(captured.format()) {
        return Err(SandboxStoreError::Conflict.into());
    }
    require_source(store, captured.active_head(), &admitted, scope).await?;
    if step.is_some() {
        require_source(store, captured.active_head(), &latest, scope).await?;
    }
    let logs =
        match recovery_receipt_event(result_phase(stored.work.phase), stored.result.through_seq) {
            Some(sequence) => {
                capture::points_transaction(store, &captured, &[sequence], scope).await?
            }
            None => Vec::new(),
        };
    stored.result.require_logs(&stored.work, &logs)?;
    Ok(Some(stored))
}

/// Call only with an original witness verified by `read` in this same scope.
/// A later Completed result needs positive current publication evidence; a
/// revision increase or matching incarnation alone never grants this proof.
// formal: core — Select retained Agent validation or current publication readback from the original coordinates. | MongoDB driver and BSON | Compare the retained digest, or read the current publication and compare its position. Also decided by agent_capacity_recovery::current_result::current_result_publication_matches, agent_log_storage::rollout_slots::rules::slot_fingerprint_matches. | agent_capacity_recovery::current_result::current_result_action
pub async fn require_current_result<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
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
            if !same_digest(stored, current)? {
                return Err(SandboxStoreError::Conflict.into());
            }
            return Ok(());
        }
        CurrentResultAction::ReadCurrentPublication => {}
        CurrentResultAction::Refuse => return Err(SandboxStoreError::Conflict.into()),
    }
    let proof = current_publication::capture(store, current, scope).await?;
    let latest = proof.require_current(store, current, scope)?;
    if !current_result_publication_matches(position, latest.result_revision, latest.last_seq) {
        return Err(SandboxStoreError::Conflict.into());
    }
    Ok(())
}

#[doc(hidden)]
// formal: core — Compare the observed Agent revision and log sequence with the retained position. | layer2_core Agent | Project both positions and the phase. | agent_capacity_recovery::current_result::current_result_action
pub fn same_result_position(current: &Agent, stored: &StoredRecovery) -> bool {
    matches!(
        current_result_action(
            retained_position(stored),
            current_position(current),
            result_phase(stored.work.phase),
        ),
        CurrentResultAction::CheckRetainedAgent
    )
}

// formal: core — Compare the retained digest with the whole observed Agent. | BSON and SHA-256 | Digest the Agent in the result domain. | agent_log_storage::rollout_slots::rules::slot_fingerprint_matches
fn same_digest(stored: &StoredRecovery, current: &Agent) -> Result<bool, SandboxStoreError> {
    let computed = publication::result_digest(current)?;
    Ok(slot_fingerprint_matches(
        &fingerprint(&stored.result.agent_digest),
        &fingerprint(&computed),
    ))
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

#[doc(hidden)]
// formal: core — Apply the recovery publication source and continuity checks after verifying the original request and result. | Layer 2 work and BSON | Validate the work, the admission and the result before the identities. Also decided by agent_capacity_recovery::result_rules::recovery_identity_matches, agent_capacity_recovery::receipt_read::recovery_receipt_step and agent_capacity_recovery::receipt_binding::recovery_digest_kept. | agent_capacity_recovery::receipt_binding::recovery_receipt_bound
pub fn verify_binding(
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
    let binding = RecoveryBinding {
        agent,
        request,
        incarnation: (&latest.incarnation, &incarnation(current)),
        key: (&latest.publication_key, &latest_key),
        admitted: publication_values(admitted),
        latest: publication_values(latest),
        failure_seq: work.request.failure_seq,
        retained: retained_position(stored),
        current: current_position(current),
    };
    if !recovery_receipt_bound(&binding) {
        return Err(SandboxStoreError::Conflict);
    }
    let retained = same_result_position(current, stored);
    if !recovery_digest_kept(retained, || same_digest(stored, current))? {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

#[doc(hidden)]
// formal: blocked — Format the original recovery publication key and numbered revision. | Rust formatting | The boundary case compares the whole key. | recovery_receipts::a_step_key_names_its_revision
pub fn step_key(key: &str, revision: u64) -> String {
    format!("{key}:step:{revision}")
}

// formal: core — Decode a found receipt, preserve a driver error, and keep absence unresolved. | MongoDB driver and BSON | Read the one row of this publication on the caller's transaction. | agent_capacity_recovery::receipt_read::recovery_publication_row
async fn publication<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    current: &Agent,
    key: &str,
    scope: &mut TransactionScope<'_>,
) -> Result<Publication, TransactionLogError> {
    let id = publication::identity(current.id.as_str(), &incarnation(current), key);
    let observed = scope
        .find_one(&store.segments.publications, doc! {"_id": id})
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

#[doc(hidden)]
// formal: core — Select the seal read and verify the addressed predecessor in the same transaction. | MongoDB driver and BSON | Read the one addressed seal on the caller's transaction. Also decided by agent_capacity_recovery::source_receipt::source_predecessor. | agent_capacity_recovery::source_receipt::rules::recovery_source_head
pub async fn require_source<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    head: &Head,
    receipt: &Publication,
    scope: &mut TransactionScope<'_>,
) -> Result<(), TransactionLogError> {
    let ordinal = match source_head(receipt, head) {
        ReceiptHead::Invalid => return Err(SandboxStoreError::Conflict.into()),
        ReceiptHead::Current => return Ok(()),
        ReceiptHead::Predecessor(ordinal) => ordinal,
    };
    let id = Seal::identity(&head.agent_id, &head.incarnation, ordinal);
    let row = scope
        .find_one(&store.segments.seals, doc! {"_id": id})
        .await
        .map_err(TransactionLogError::Driver)?
        .ok_or(SandboxStoreError::Conflict)?;
    let seal = Seal::read(row)?;
    if !source_predecessor(receipt, head, ordinal, &seal) {
        return Err(SandboxStoreError::Conflict.into());
    }
    Ok(())
}
