//! Publish on the staged log only while its witness and its source are unchanged.
use super::{lineage, selection::AdoptionStore};
use crate::{
    agent_access_requests::worker_rules::exactly_one_match,
    agent_admission_errors::ApplyError,
    agent_log_segments::{
        capture::{capture_transaction, CapturedLog},
        read_observation::ReadPort,
        transaction_scope::{TransactionIdentity, TransactionScope},
        writer_admission::Admission,
        writer_bootstrap::BootstrapPlan,
        writer_commit::rules::stored_exactly,
    },
    agent_log_storage::{
        publication_admission::{fingerprint, PublicationIdentity},
        rollout_slots::rules::slot_fingerprint_matches,
    },
    agent_worker_transaction::adoption_witness::{
        rules::published_state, unresolved, State, Witness, FIELD,
    },
    core_store::CoreStore,
};
use layer2_core::{
    sandbox::{
        store::{AgentWorkMutation, SandboxStoreError},
        Agent, SandboxEvent, SandboxEventKind,
    },
    AgentId,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

/// The admitted witness with the staged generation of its log.
pub struct Prepared {
    pub(super) witness: Witness,
    pub admission: Admission,
    pub bootstrap: BootstrapPlan,
}

impl Prepared {
    // formal: no decision — Name the original operation of the witness.
    pub fn operation(&self) -> PublicationIdentity {
        self.witness.operation()
    }

    // formal: no decision — Ask the witness for its lease.
    pub fn lease_live(&self) -> bool {
        self.witness.lease_live()
    }

    // formal: no decision — Hold and publish the witness of the staged log.
    pub fn fence_fields(
        &self,
        filter: &mut Document,
        fields: &mut Document,
    ) -> Result<(), ApplyError> {
        hold_witness(&self.witness, filter, fields)
    }

    // formal: no decision — Bind the event to the witness of the staged log.
    pub async fn bind_sandbox_event(
        &self,
        store: &CoreStore,
        event: &SandboxEvent,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        bind_event(&self.witness, store, event, session).await
    }

    // formal: no decision — Capture the source of the staged log.
    pub async fn capture<A: Sync, P: ReadPort>(
        &self,
        store: &AdoptionStore<'_, A, P>,
        row: &Document,
        current: &Agent,
        mutation: &AgentWorkMutation,
        scope: &mut TransactionScope<'_>,
    ) -> Result<CapturedLog<TransactionIdentity>, ApplyError> {
        capture_source(&self.witness, store, row, current, mutation, scope).await
    }
}

/// Hold the admitted witness under its live lease and publish it with the Agent.
#[doc(hidden)]
// formal: core — Only the admitted witness under its live lease can become published. | BSON document builder | Copy the witness and store the verified state in the same write. Also decided by agent_worker_transaction::adoption_witness::rules::server_lease. | agent_worker_transaction::adoption_witness::rules::published_state
pub fn hold_witness(
    witness: &Witness,
    filter: &mut Document,
    fields: &mut Document,
) -> Result<(), ApplyError> {
    let state = published_state(witness.state).ok_or_else(unresolved)?;
    let mut publication = witness.clone();
    publication.state = state;
    filter.insert(FIELD, witness.document()?);
    filter.insert("$expr", witness.lease_server_expression());
    fields.insert(FIELD, publication.document()?);
    Ok(())
}

// formal: blocked — Copy the witness in its published state. | Rust clone of BSON values | Only the state is changed. | adoption_prepared::a_publication_holds_its_witness_and_marks_it
fn published(witness: &Witness) -> Witness {
    let mut published = witness.clone();
    published.state = State::Published;
    published
}

/// Record the Sandbox event of the publication in the witness that it has just published.
#[doc(hidden)]
// formal: core — Write the sequence of the event only into the one published witness. | BSON and MongoDB driver | Select the Agent of the event and its published witness on the same session. | agent_access_requests::worker_rules::exactly_one_match
pub async fn bind_event(
    witness: &Witness,
    store: &CoreStore,
    event: &SandboxEvent,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let mut published = published(witness);
    let expected = published.document()?;
    published.sandbox_event_seq = Some(event.seq);
    let agent = event_agent(&event.kind).ok_or_else(unresolved)?;
    let saved = store
        .agents()
        .update_one(
            doc! {"_id": agent.as_str(), FIELD: expected},
            doc! {"$set": {FIELD: published.document()?}},
        )
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    if !exactly_one_match(saved.matched_count) {
        return Err(unresolved());
    }
    Ok(())
}

/// Prove the staged source again in the transaction of the publication, and capture its log.
#[doc(hidden)]
// formal: core — Capture the log only behind the unchanged witness, source and parents. | Layer 2 Agent, BSON, clock and MongoDB driver | Read and fence the parents on the same session before the capture. Also decided by agent_log_storage::rollout_slots::rules::slot_fingerprint_matches. | agent_log_segments::writer_commit::rules::stored_exactly
pub async fn capture_source<A: Sync, P: ReadPort>(
    witness: &Witness,
    store: &AdoptionStore<'_, A, P>,
    row: &Document,
    current: &Agent,
    mutation: &AgentWorkMutation,
    scope: &mut TransactionScope<'_>,
) -> Result<CapturedLog<TransactionIdentity>, ApplyError> {
    let stored = Witness::read(row)?;
    if !stored_exactly(stored.as_ref(), witness, <Witness as PartialEq>::eq) {
        return Err(unresolved());
    }
    witness.require_source(current, mutation)?;
    let parents = lineage::read(store.core, current, store.read_sandbox, scope).await?;
    parents.require(current, mutation, &layer2_core::now_rfc3339())?;
    let proof = parents.proof().map_err(ApplyError::Domain)?;
    if !slot_fingerprint_matches(&fingerprint(&proof), &fingerprint(&witness.lineage)) {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    parents.fence(store.core, current, scope).await?;
    Ok(capture_transaction(store.log, current, scope).await?)
}

/// The Agent whose status change the publication reports.
#[doc(hidden)]
// formal: blocked — Name the Agent of a status change. | Layer 2 Sandbox event | Every other event names none; the test asks each kind. | adoption_prepared::only_a_status_change_names_its_agent
pub fn event_agent(kind: &SandboxEventKind) -> Option<&AgentId> {
    match kind {
        SandboxEventKind::AgentStatusChanged { agent_id, .. } => Some(agent_id),
        _ => None,
    }
}
