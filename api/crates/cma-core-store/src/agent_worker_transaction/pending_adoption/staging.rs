//! Admit a witness in a short transaction, then stage its log before any publication refers to it.
use super::{
    prepared::Prepared,
    retirement::rules::retired_position,
    selection::{AdoptionStore, Source},
};
use crate::{
    agent_access_requests::worker_rules::exactly_one_match,
    agent_admission_errors::ApplyError,
    agent_capacity_recovery::observations::{
        cohort,
        rules::{Outcome, Stage},
    },
    agent_log_segments::{
        log_store::agent_database,
        read_observation::ReadPort,
        writer_admission::{self, Admission},
        writer_bootstrap,
        writer_commit::rules::stored_exactly,
        writer_gate::{self, slots},
    },
    agent_log_storage::publication_admission::rules::AdmissionKind,
    agent_worker_transaction::{
        adoption_witness::{unavailable, unresolved, Witness, FIELD},
        skill_result::rules::stored_parent,
    },
    transaction_terminal::{
        publication::{commit_transaction, start_transaction},
        GuardedTerminal as _,
    },
    DOCUMENT_SCHEMA_VERSION,
};
use layer2_core::sandbox::{store::SandboxStoreError, AgentWorkLease};
use mongodb::{
    bson::{doc, DateTime, Document},
    ClientSession,
};

pub mod rules;
use rules::{
    admission_end, admission_step, gate_step, replaced_witness, staging_error, work_lease_open,
    AdmissionStep, GateStep, Replaced,
};

/// A committed admission with the permit that its staging uses up.
pub struct Admitted {
    admission: Admission,
    permit: slots::Permit,
    fresh: bool,
}

/// Commit the admission of this witness, or report that a gate has closed before a first one.
// formal: core — Hand over the admission only after its known commit. | MongoDB driver and metrics recorder | Abort a refused admission, and count each end once. Also decided by agent_worker_transaction::pending_adoption::staging::rules::staging_error. | agent_worker_transaction::pending_adoption::staging::rules::admission_end
pub async fn admit_source<A: Sync, P: ReadPort>(
    store: &AdoptionStore<'_, A, P>,
    source: &Source,
) -> Result<Option<Admitted>, SandboxStoreError> {
    let client = store.log.client;
    let mut session = client.start_session().await.map_err(|_| unavailable())?;
    start_transaction(&mut session)
        .await
        .map_err(|_| unavailable())?;
    let admitted = match write_admission(store, source, &mut session).await {
        Ok(Some(admitted)) => admitted,
        Ok(None) => {
            session.abort_guarded().await.map_err(|_| unavailable())?;
            cohort(Stage::Blocked, Outcome::KnownAbort);
            return Ok(None);
        }
        Err(error) => {
            if let Err(abort) = session.abort_guarded().await {
                tracing::debug!(error_kind = ?abort.kind, "Aborting pending publication staging failed");
            }
            return Err(reported(error));
        }
    };
    let end = admission_end(commit_transaction(&mut session).await, admitted.fresh);
    if let Some((stage, outcome)) = end.count {
        cohort(stage, outcome);
    }
    if !end.admitted {
        return Err(unavailable());
    }
    Ok(Some(admitted))
}

/// Build the invisible generation of an admitted witness.
// formal: no decision — Stage the original operation under its admission and keep the result with the witness.
pub async fn stage<A: Sync, P: ReadPort>(
    store: &AdoptionStore<'_, A, P>,
    source: Source,
    admitted: Admitted,
) -> Result<Prepared, SandboxStoreError> {
    let operation = source.witness.operation();
    let bootstrap = writer_bootstrap::stage(
        store.log,
        &source.current,
        &operation,
        &admitted.admission,
        admitted.permit,
    )
    .await
    .map_err(|error| reported(error.into()))?;
    Ok(Prepared {
        witness: source.witness,
        admission: admitted.admission,
        bootstrap,
    })
}

// formal: core — Admit the witness on its unchanged Agent, or read the admission that it already has. | Layer 2 Agent, clock, BSON and MongoDB driver | Every read and write runs on the session of the admission. Also decided by agent_worker_transaction::skill_result::rules::stored_parent, agent_log_segments::writer_commit::rules::stored_exactly, agent_worker_transaction::pending_adoption::staging::rules::work_lease_open. | agent_worker_transaction::pending_adoption::staging::rules::admission_step
async fn write_admission<A: Sync, P: ReadPort>(
    store: &AdoptionStore<'_, A, P>,
    source: &Source,
    session: &mut ClientSession,
) -> Result<Option<Admitted>, ApplyError> {
    let (current, witness) = (&source.current, &source.witness);
    let database = agent_database(store.log);
    let operation = witness.operation();
    let row = store
        .log
        .agents
        .find_one(doc! {"_id": current.id.as_str()})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    let row = stored_parent(row).map_err(|_| unresolved())?;
    let read = (store.read_agent)(&row).map_err(ApplyError::Domain)?;
    if !stored_exactly(Some(&read), current, PartialEq::eq) {
        return Err(unresolved());
    }
    let stored = Witness::read(&row)?;
    let now = layer2_core::now_rfc3339();
    let lease = current.work.lease.as_ref();
    let expires = lease.map(|lease| lease.expires_at.as_str());
    if !work_lease_open(expires, &now, |expires, now| expires > now) {
        return Err(unresolved());
    }
    let same = stored_exactly(stored.as_ref(), witness, PartialEq::eq);
    let (admission, fresh) = match admission_step(same, stored == source.earlier, store.enabled) {
        AdmissionStep::Reuse => {
            let admission = writer_admission::read(&database, current, &operation, session)
                .await?
                .ok_or_else(unresolved)?;
            admission
                .permits(current, &operation, AdmissionKind::Activation)
                .map_err(ApplyError::Domain)?;
            (admission, false)
        }
        AdmissionStep::Admit => {
            let selected = writer_gate::selects_pending_worker(&database, current, session).await?;
            match gate_step(selected, stored.is_some()) {
                GateStep::Admit => {}
                GateStep::Skip => return Ok(None),
                GateStep::Refuse => return Err(unresolved()),
            }
            let admission = writer_admission::admit_pending_worker(
                &database, current, &operation, &now, session,
            )
            .await?;
            mark(store, source, stored.as_ref(), session).await?;
            (admission, true)
        }
        AdmissionStep::Refuse => return Err(unresolved()),
    };
    let permit = slots::claim(
        &database,
        current,
        &operation,
        &admission,
        DateTime::now(),
        session,
    )
    .await?
    .ok_or_else(unresolved)?;
    Ok(Some(Admitted {
        admission,
        permit,
        fresh,
    }))
}

// formal: core — Write the witness into the one unchanged Agent row in place of the witness that permits it. | Layer 2 Agent, BSON and MongoDB driver | The row is selected by its positions, its work lease and its earlier witness. Also decided by agent_worker_transaction::pending_adoption::retirement::rules::retired_position, agent_access_requests::worker_rules::exactly_one_match. | agent_worker_transaction::pending_adoption::staging::rules::replaced_witness
async fn mark<A: Sync, P: ReadPort>(
    store: &AdoptionStore<'_, A, P>,
    source: &Source,
    earlier: Option<&Witness>,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let current = &source.current;
    let permitted = match earlier {
        Some(earlier) => earlier.permits_replacement(current),
        None => false,
    };
    let marker = match replaced_witness(earlier, permitted) {
        Replaced::Nothing => doc! {"$exists": false},
        Replaced::Witness(earlier) => earlier.document()?,
        Replaced::Refused => return Err(unresolved()),
    };
    let lease = current.work.lease.as_ref();
    let position = retired_position(
        current.revision,
        current.conversation.last_seq,
        lease.map(|lease| lease.fence),
    );
    let (Some(lease), Some(position)) = (lease, position) else {
        return Err(unresolved());
    };
    let written = store
        .log
        .agents
        .update_one(
            admitted_row(current.id.as_str(), lease, position, marker),
            doc! {"$set": {FIELD: source.witness.document()?}},
        )
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    if !exactly_one_match(written.matched_count) {
        return Err(unresolved());
    }
    Ok(())
}

// formal: core — Stage only the exact Agent, schema, position, work lease and earlier witness. | BSON document builder | The marker, holder and expiry remain on the same atomic selector. | agent_worker_transaction::pending_adoption::staging::rules::admission_position
fn admitted_row(
    agent: &str,
    lease: &AgentWorkLease,
    position: (i64, i64, i64),
    marker: Document,
) -> Document {
    let guard = rules::admission_position(
        agent,
        DOCUMENT_SCHEMA_VERSION,
        position,
        &lease.holder,
        &lease.expires_at,
        marker,
    );
    doc! {
        "_id": guard.agent,
        "document_schema_version": guard.schema,
        "revision": guard.revision,
        "last_seq": guard.sequence,
        "work_lease_holder": guard.holder,
        "work_lease_fence": guard.fence,
        "work_lease_expires_at": guard.expires,
        FIELD: guard.marker,
    }
}

// formal: core — Report a refusal of the store unchanged and hide the driver error. | Layer 2 store error | Hand over both fixed answers. | agent_worker_transaction::pending_adoption::staging::rules::staging_error
fn reported(error: ApplyError) -> SandboxStoreError {
    staging_error(error, SandboxStoreError::Conflict, unavailable())
}
