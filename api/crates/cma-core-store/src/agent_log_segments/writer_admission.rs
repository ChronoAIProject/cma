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
    writer_gate,
};
use cma_kit_mongo::transactions::is_duplicate_key;

pub use crate::agent_log_storage::publication_admission::{
    Admission, AdmissionKind, ADMISSIONS as COLLECTION, PENDING_WORKER_PREFIX,
};
use crate::{
    agent_log_reader_rules::AdmissionRead,
    agent_log_storage::publication_admission::insert_admission,
};
#[doc(hidden)]
#[path = "writer_admission_rules.rs"]
pub mod rules;

// formal: core — Preserve exact admission identity and durable binding classification. | BSON and MongoDB | Read the planned ID under the caller's budget and session, then classify the decoded row by its binding. | agent_log_segments::writer_admission::rules::admission_lookup
pub async fn read(
    database: &Database,
    agent: &Agent,
    operation: &PublicationIdentity,
    session: &mut ClientSession,
) -> Result<Option<Admission>, TransactionLogError> {
    operation.validate()?;
    let incarnation = digest::incarnation(agent);
    let id = publication::identity(agent.id.as_str(), &incarnation, &operation.key);
    let lookup = rules::admission_lookup(&id);
    let row = crate::stale_turns::proof_budget::find_with_proof_budget(
        &database.collection::<Document>(lookup.collection),
        doc! { (lookup.id_field): lookup.id },
        session,
        lookup.snapshot,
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
// formal: core — Reject pending-worker keys before ordinary gate admission. | MongoDB | Use the proved ordinary entry plan before I/O. | agent_log_segments::writer_admission::rules::admission_plan
pub async fn admit_publication(
    database: &Database,
    agent: &Agent,
    operation: &PublicationIdentity,
    kind: AdmissionKind,
    admitted_at: &str,
    session: &mut ClientSession,
) -> Result<Admission, TransactionLogError> {
    let plan = rules::admission_plan(&operation.key, rules::AdmissionEntry::Ordinary(kind))
        .ok_or(SandboxStoreError::Conflict)?;
    admit_bound(database, agent, operation, plan, admitted_at, session).await
}

/// This namespace is exclusively admitted alongside the worker's durable witness.
// formal: core — Require the reserved namespace before pending-worker admission. | MongoDB | Use the proved pending-worker entry and capacity fence plan. | agent_log_segments::writer_admission::rules::admission_plan
pub async fn admit_pending_worker(
    database: &Database,
    agent: &Agent,
    operation: &PublicationIdentity,
    admitted_at: &str,
    session: &mut ClientSession,
) -> Result<Admission, TransactionLogError> {
    let plan = rules::admission_plan(&operation.key, rules::AdmissionEntry::PendingWorker)
        .ok_or(SandboxStoreError::Conflict)?;
    admit_bound(database, agent, operation, plan, admitted_at, session).await
}

// formal: core — Return an earlier admission of the same operation. | BSON and MongoDB | Read it on the original session, check its permit and report an orphan as a conflict. | agent_log_segments::writer_admission::rules::existing_admission
async fn existing(
    database: &Database,
    agent: &Agent,
    operation: &PublicationIdentity,
    plan: &rules::AdmissionPlan,
    session: &mut ClientSession,
) -> Result<Option<Admission>, TransactionLogError> {
    match rules::existing_admission(plan, read(database, agent, operation, session).await?) {
        rules::ExistingAdmission::Existing(existing) => {
            existing.permits(agent, operation, plan.kind)?;
            Ok(Some(existing))
        }
        // A fresh pending-witness insert and its admission are atomic.
        // An orphan row cannot prove that the recovery gate was fenced.
        rules::ExistingAdmission::Conflict => Err(SandboxStoreError::Conflict.into()),
        rules::ExistingAdmission::Fence => Ok(None),
    }
}

// formal: core — Read the Agent revision and position at their signed widths. | Layer 2 Agent | Report a value above the signed range as corrupt. | agent_log_segments::writer_admission::rules::signed_admission_position
fn signed_position(agent: &Agent) -> Result<(i64, i64), SandboxStoreError> {
    rules::signed_admission_position(agent.revision, agent.conversation.last_seq)
        .ok_or_else(corrupt)
}

// formal: core — Store the recovery proof only as the plan allows. | BSON and MongoDB | Return an earlier admission or fence the required gates in order before the insert. The earlier admission and the position name their own rules. | agent_log_segments::writer_admission::rules::stored_recovery_proof
async fn admit_bound(
    database: &Database,
    agent: &Agent,
    operation: &PublicationIdentity,
    plan: rules::AdmissionPlan,
    admitted_at: &str,
    session: &mut ClientSession,
) -> Result<Admission, TransactionLogError> {
    if let Some(existing) = existing(database, agent, operation, &plan, session).await? {
        return Ok(existing);
    }
    let writer_gate = writer_gate::select_and_fence(database, plan.writer, agent, session)
        .await?
        .ok_or_else(closed)?;
    let recovery_gate = match &plan.recovery {
        rules::RecoveryFence::Skip => None,
        rules::RecoveryFence::FenceOnly(name) | rules::RecoveryFence::FenceAndStore(name) => Some(
            writer_gate::select_and_fence(database, *name, agent, session)
                .await?
                .ok_or_else(closed)?,
        ),
    };
    let (expected_agent_revision, expected_seq) = signed_position(agent)?;
    let value = Admission {
        id: publication::identity(
            agent.id.as_str(),
            &digest::incarnation(agent),
            &operation.key,
        ),
        format_version: plan.format,
        agent_id: agent.id.0.clone(),
        incarnation: digest::incarnation(agent),
        owner: agent.owner.as_str().into(),
        publication_key: operation.key.clone(),
        fingerprint: operation.fingerprint.clone(),
        appended_at: operation.appended_at.clone(),
        expected_agent_revision,
        expected_seq,
        admitted_at: admitted_at.into(),
        kind: plan.kind,
        writer_gate,
        // Compatible Activation readers require null here. The reserved key
        // and the witness installed by the caller bind this dual-gate grant.
        recovery_gate: rules::stored_recovery_proof(&plan.recovery, recovery_gate),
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
