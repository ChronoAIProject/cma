//! Immutable admission of one exact publication. Closure can finish a finite
//! admitted batch; it cannot turn a prior turn or worker lease into an unlimited
//! permit for future output or different payloads. A fresh lease may advance the
//! aggregate revision; it does not change the original logical publication.
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::{
    bson::{self, doc, Document},
    ClientSession, Database,
};

use super::TransactionLogError;
use super::{
    corrupt, digest,
    publication::{self, PublicationIdentity},
    writer_gate::{self, GateName},
};
use cma_kit_mongo::transactions::is_duplicate_key;

pub use crate::agent_log_storage::publication_admission::{
    Admission, AdmissionKind, ADMISSIONS as COLLECTION, PENDING_WORKER_PREFIX,
};
use crate::{
    agent_log_reader_rules::{admission_gate_policy, pending_worker_key, AdmissionRead},
    agent_log_storage::publication_admission::insert_admission,
};

// formal: open — Preserve exact admission identity and durable binding classification.
pub async fn read(
    database: &Database,
    agent: &Agent,
    operation: &PublicationIdentity,
    session: &mut ClientSession,
) -> Result<Option<Admission>, TransactionLogError> {
    operation.validate()?;
    let incarnation = digest::incarnation(agent);
    let row = crate::stale_turns::proof_budget::find_with_proof_budget(
        &database.collection::<Document>(COLLECTION),
        doc! {"_id":publication::identity(agent.id.as_str(), &incarnation, &operation.key)},
        session,
        false,
    )
    .await
    .map_err(TransactionLogError::Driver)?;
    let value = row.map(Admission::read).transpose()?;
    if let Some(value) = &value {
        match value.binding(agent, &incarnation, operation) {
            AdmissionRead::Corrupt => return Err(corrupt().into()),
            AdmissionRead::Conflict => return Err(SandboxStoreError::Conflict.into()),
            AdmissionRead::Current => {}
        }
    }
    Ok(value)
}

/// Run before the publication transaction, using the same stable request key,
/// fingerprint and timestamp across known-abort retries. Commit uncertainty
/// must be resolved by reading this exact admission before proceeding.
// formal: open — Reject pending-worker keys before ordinary gate admission.
pub async fn admit_publication(
    database: &Database,
    agent: &Agent,
    operation: &PublicationIdentity,
    kind: AdmissionKind,
    admitted_at: &str,
    session: &mut ClientSession,
) -> Result<Admission, TransactionLogError> {
    if pending_worker_key(&operation.key) {
        return Err(SandboxStoreError::Conflict.into());
    }
    admit_bound(
        database,
        agent,
        operation,
        kind,
        admitted_at,
        false,
        session,
    )
    .await
}

/// This namespace is exclusively admitted alongside the worker's durable witness.
// formal: open — Require the reserved namespace before pending-worker admission.
pub async fn admit_pending_worker(
    database: &Database,
    agent: &Agent,
    operation: &PublicationIdentity,
    admitted_at: &str,
    session: &mut ClientSession,
) -> Result<Admission, TransactionLogError> {
    if !pending_worker_key(&operation.key) {
        return Err(SandboxStoreError::Conflict.into());
    }
    admit_bound(
        database,
        agent,
        operation,
        AdmissionKind::Activation,
        admitted_at,
        true,
        session,
    )
    .await
}

// formal: open — Fence the required gates in order before the immutable admission insert.
async fn admit_bound(
    database: &Database,
    agent: &Agent,
    operation: &PublicationIdentity,
    kind: AdmissionKind,
    admitted_at: &str,
    pending_worker: bool,
    session: &mut ClientSession,
) -> Result<Admission, TransactionLogError> {
    let gates = admission_gate_policy(kind == AdmissionKind::CapacityRecovery, pending_worker);
    if let Some(existing) = read(database, agent, operation, session).await? {
        if !gates.allow_existing {
            // A fresh pending-witness insert and its admission are atomic.
            // An orphan row cannot prove that the recovery gate was fenced.
            return Err(SandboxStoreError::Conflict.into());
        }
        existing.permits(agent, operation, kind)?;
        return Ok(existing);
    }
    let writer_gate = writer_gate::select_and_fence(database, GateName::Segments, agent, session)
        .await?
        .ok_or_else(closed)?;
    let recovery_gate = if gates.fence_recovery {
        Some(
            writer_gate::select_and_fence(database, GateName::CapacityRecovery, agent, session)
                .await?
                .ok_or_else(closed)?,
        )
    } else {
        None
    };
    let value = Admission {
        id: publication::identity(
            agent.id.as_str(),
            &digest::incarnation(agent),
            &operation.key,
        ),
        format_version: 1,
        agent_id: agent.id.0.clone(),
        incarnation: digest::incarnation(agent),
        owner: agent.owner.as_str().into(),
        publication_key: operation.key.clone(),
        fingerprint: operation.fingerprint.clone(),
        appended_at: operation.appended_at.clone(),
        expected_agent_revision: i64::try_from(agent.revision).map_err(|_| corrupt())?,
        expected_seq: i64::try_from(agent.conversation.last_seq).map_err(|_| corrupt())?,
        admitted_at: admitted_at.into(),
        kind,
        writer_gate,
        // Compatible Activation readers require null here. The reserved key
        // and the witness installed by the caller bind this dual-gate grant.
        recovery_gate: recovery_gate.filter(|_| gates.store_recovery),
    };
    value.validate()?;
    insert_admission(
        database,
        bson::serialize_to_document(&value).map_err(|_| corrupt())?,
        session,
    )
    .await
    .map_err(|error| {
        if is_duplicate_key(&error) {
            TransactionLogError::Domain(SandboxStoreError::Conflict)
        } else {
            TransactionLogError::Driver(error)
        }
    })?;
    Ok(value)
}

// formal: no decision — Construct the original closed-admission error.
fn closed() -> SandboxStoreError {
    SandboxStoreError::Unavailable(
        "Agent log publication admission is closed; retain the original operation".into(),
    )
}
