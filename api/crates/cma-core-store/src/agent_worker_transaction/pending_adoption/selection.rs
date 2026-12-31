//! Select the original publication that first adopts the log of its Agent.
use super::{is_publication, lineage};
use crate::{
    agent_admission_errors::ApplyError,
    agent_capacity_recovery::observations::{
        cohort,
        rules::{Outcome, Stage},
    },
    agent_log_segment_reads::is_capacity_refusal,
    agent_log_segments::{
        capture::{capture_transaction, CaptureStore},
        keyed::settlement::recorded,
        log_store::agent_database,
        publication,
        transaction_scope::{TransactionIdentity, TransactionScope},
        writer_commit::rules::stored_exactly,
        writer_gate,
        writer_plan::needs_normal_rollover,
        writer_readback::reconcile_scoped,
        TransactionLogError,
    },
    agent_worker_capacity::publication_capacity,
    agent_worker_transaction::{
        adoption_witness::{identity, pending_step, unresolved, Witness, FIELD},
        publication_log::final_agent_and_logs,
        skill_result::rules::stored_parent,
    },
    core_store::CoreStore,
    sandbox_storage::event_records::{event_id, read_event},
};
use layer2_core::sandbox::{
    store::{AgentWorkMutation, AgentWorkPublicationParents, SandboxStoreError},
    Agent, Sandbox, SandboxEvent,
};
use mongodb::bson::{doc, Document};

pub mod rules;
use rules::{
    concerns_adoption, fresh_adoption, ordinary_capacity, ordinary_continues, recorded_event,
    replacement_allowed, replay_recorded, selection_count, stored_step, EventProof, StoredStep,
};

/// The application's log store with its adoption switch and its row readers.
pub struct AdoptionStore<'a, S> {
    pub log: &'a S,
    pub core: &'a CoreStore,
    pub enabled: bool,
    pub read_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    pub read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
}

/// The unchanged Agent and the witness that its staging admits.
pub struct Source {
    pub(super) current: Agent,
    pub(super) witness: Witness,
    pub(super) earlier: Option<Witness>,
}

/// How one publication goes on after its Agent row was read.
pub enum Selection {
    Ordinary,
    /// The transaction ends, and the log is staged before the next attempt.
    Stage(Box<Source>),
    Replayed,
}

/// Decide in the transaction of a publication whether it adopts the log.
// formal: core — Stage or replay the witness of this publication, select a new adoption or leave the publication ordinary. | Layer 2 Agent, BSON, MongoDB driver and metrics recorder | Read the witness first, then the gates and the source on the same session. Also decided by agent_worker_transaction::pending_adoption::selection::rules::concerns_adoption, agent_worker_transaction::pending_adoption::selection::rules::replacement_allowed, agent_worker_transaction::pending_adoption::selection::rules::fresh_adoption, agent_worker_transaction::pending_adoption::selection::rules::selection_count. | agent_worker_transaction::pending_adoption::selection::rules::stored_step
pub async fn select<S: CaptureStore<Identity = TransactionIdentity>>(
    store: &AdoptionStore<'_, S>,
    row: &Document,
    current: &Agent,
    mutation: &AgentWorkMutation,
    segmented: bool,
    observed: Option<AgentWorkPublicationParents>,
    scope: &mut TransactionScope<'_>,
) -> Result<Selection, ApplyError> {
    let publication = is_publication(current, mutation);
    let pending = pending_step(current);
    if !concerns_adoption(publication, pending, row.contains_key(FIELD)) {
        return Ok(Selection::Ordinary);
    }
    let mut earlier = None;
    if let Some(witness) = Witness::read(row)? {
        match stored_step(
            witness.expected_revision,
            mutation.expected_agent_revision,
            witness.state,
            segmented,
            pending,
        ) {
            StoredStep::Continue => {}
            StoredStep::Replace => {
                // A superseding lifecycle intent uses its own ordinary cleanup paths.
                let permitted = witness.permits_replacement(current);
                if !replacement_allowed(publication, store.enabled, permitted) {
                    return Err(unresolved());
                }
                earlier = Some(witness);
            }
            StoredStep::Restage => {
                witness.require_source(current, mutation)?;
                return Ok(staged(current, witness, None));
            }
            StoredStep::Replay => {
                replay(store, &witness, mutation, scope).await?;
                return Ok(Selection::Replayed);
            }
            StoredStep::Refuse => {
                witness.require_operation(&identity(mutation, &witness.lineage)?)?;
                return Err(unresolved());
            }
        }
    }
    let Some(observed) = fresh_adoption(publication, observed, segmented, store.enabled, pending)
    else {
        return ordinary(earlier.as_ref());
    };
    let database = agent_database(store.log);
    if !writer_gate::selects_pending_worker(&database, current, scope.session()).await? {
        return ordinary(earlier.as_ref());
    }
    cohort(Stage::Scanned, Outcome::Observed);
    let selected = select_source(store, current, mutation, observed, scope).await;
    let (stage, outcome) = selection_count(selected.as_ref().ok().map(Option::is_some));
    cohort(stage, outcome);
    match selected? {
        Some(witness) => Ok(staged(current, witness, earlier)),
        None => ordinary(earlier.as_ref()),
    }
}

// formal: no decision — Keep the Agent as it was read beside its witness and the one it replaces.
fn staged(current: &Agent, witness: Witness, earlier: Option<Witness>) -> Selection {
    Selection::Stage(Box::new(Source {
        current: current.clone(),
        witness,
        earlier,
    }))
}

// formal: core — Leave the publication ordinary, or refuse it when it had to replace a witness. | Agent witness | Report the unresolved adoption. | agent_worker_transaction::pending_adoption::selection::rules::ordinary_continues
fn ordinary(earlier: Option<&Witness>) -> Result<Selection, ApplyError> {
    if ordinary_continues(earlier) {
        Ok(Selection::Ordinary)
    } else {
        Err(unresolved())
    }
}

// formal: core — Prove a published witness by its recorded publication and Sandbox event. | Layer 2 Agent, BSON and MongoDB driver | Rebuild the original operation and logs, then read both on the same session. | agent_worker_transaction::pending_adoption::selection::rules::replay_recorded
async fn replay<S: CaptureStore<Identity = TransactionIdentity>>(
    store: &AdoptionStore<'_, S>,
    witness: &Witness,
    mutation: &AgentWorkMutation,
    scope: &mut TransactionScope<'_>,
) -> Result<(), ApplyError> {
    let operation = identity(mutation, &witness.lineage)?;
    witness.require_operation(&operation)?;
    let logs = witness.logs(mutation)?;
    let result = publication::result_digest(&mutation.agent).map_err(ApplyError::Domain)?;
    let outcome = reconcile_scoped(
        store.log,
        &operation,
        &mutation.agent,
        &logs,
        &result,
        scope,
    )
    .await
    .map_err(ApplyError::Domain)?;
    if !replay_recorded(recorded(&outcome)) {
        return Err(unresolved());
    }
    require_sandbox_event(store.core, witness, mutation, scope).await
}

#[doc(hidden)]
// formal: core — Require exactly the Sandbox event that was recorded with the publication. | Layer 2 Sandbox event, BSON and MongoDB driver | Read the event at the witnessed sequence and compare every field. Also decided by agent_worker_transaction::skill_result::rules::stored_parent, agent_log_segments::writer_commit::rules::stored_exactly. | agent_worker_transaction::pending_adoption::selection::rules::recorded_event
pub async fn require_sandbox_event(
    store: &CoreStore,
    witness: &Witness,
    mutation: &AgentWorkMutation,
    scope: &mut TransactionScope<'_>,
) -> Result<(), ApplyError> {
    let event = recorded_event(witness.sandbox_event_seq, mutation.sandbox_event.as_ref());
    let (seq, kind) = match event {
        EventProof::Absent => return Ok(()),
        EventProof::Refused => return Err(unresolved()),
        EventProof::Stored(seq, kind) => (seq, kind),
    };
    let expected = SandboxEvent {
        sandbox_id: mutation.agent.sandbox_id.clone(),
        seq,
        appended_at: mutation.appended_at.clone(),
        kind: kind.clone(),
    };
    let row = scope
        .find_one(
            &store.sandbox_events(),
            doc! {"_id": event_id(&expected.sandbox_id, seq)},
        )
        .await
        .map_err(ApplyError::Driver)?;
    let row = stored_parent(row).map_err(|_| unresolved())?;
    let actual = read_event(&row).map_err(ApplyError::Domain)?;
    if !stored_exactly(Some(&actual), &expected, <SandboxEvent as PartialEq>::eq) {
        return Err(unresolved());
    }
    Ok(())
}

// formal: core — Bind a new witness only to an ordinary publication that has to roll its log over on the observed parents. | Layer 2 Agent, BSON, clock and MongoDB driver | Capture the log, plan the append and read the parents on the same session. Also decided by agent_log_segments::writer_commit::rules::stored_exactly. | agent_worker_transaction::pending_adoption::selection::rules::ordinary_capacity
async fn select_source<S: CaptureStore<Identity = TransactionIdentity>>(
    store: &AdoptionStore<'_, S>,
    current: &Agent,
    mutation: &AgentWorkMutation,
    observed: AgentWorkPublicationParents,
    scope: &mut TransactionScope<'_>,
) -> Result<Option<Witness>, ApplyError> {
    let (_, logs) = final_agent_and_logs(current, mutation)?;
    if !ordinary_capacity(publication_capacity(current, mutation)) {
        return Ok(None);
    }
    let captured = capture_transaction(store.log, current, scope)
        .await
        .map_err(capture_error)?;
    let active_turn = current.conversation.active_turn;
    if !needs_normal_rollover(captured.active_head(), &logs, active_turn)
        .map_err(ApplyError::Domain)?
    {
        return Ok(None);
    }
    let lineage = lineage::read(store.core, current, store.read_sandbox, scope).await?;
    let same = <AgentWorkPublicationParents as PartialEq>::eq;
    if !stored_exactly(Some(&lineage.revisions()), &observed, same) {
        return Err(unresolved());
    }
    lineage.require(current, mutation, &layer2_core::now_rfc3339())?;
    let proof = lineage.proof().map_err(ApplyError::Domain)?;
    let operation = identity(mutation, &proof)?;
    Ok(Some(Witness::new(current, mutation, proof, operation)?))
}

/// A log over its capacity leaves the adoption unresolved. Every other error keeps its category.
#[doc(hidden)]
// formal: blocked — Report a full log as an unresolved adoption. | Layer 2 store error | Only the capacity refusal is replaced; is_capacity_refusal names it, and the category of every other error is kept. | adoption_selection::only_a_full_log_is_unresolved
pub fn capture_error(error: TransactionLogError) -> ApplyError {
    match error {
        TransactionLogError::Domain(error) if is_capacity_refusal(&error) => unresolved(),
        error => error.into(),
    }
}
