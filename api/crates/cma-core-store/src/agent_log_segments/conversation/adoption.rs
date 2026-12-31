//! Prepare optional adoption before the original publication transaction.
//! Closed/absent gates leave the legacy writer and its BSON bytes unchanged.
use crate::agent_log_segments::log_store::AgentLogs;
use futures_util::future::BoxFuture;
use layer2_core::{
    sandbox::{
        store::{AgentConversationMutation, AgentMessageCheckpoint, SandboxStoreError},
        Agent, AgentLogEntry, AgentLogKind, AgentOperationKind,
    },
    AgentId,
};
use mongodb::{bson::Document, ClientSession};

use super::{
    identity, prepare_mutation, read_agent_row, Applied, BindDomain, SequenceInterrupt,
    ValidateMutation, ValidatePreconditions,
};
use crate::{
    agent_log_codec::turn_log_document,
    agent_log_segments::{
        adoption_pressure,
        capture::{self, CaptureScope},
        incarnation, keyed,
        log_store::agent_database,
        publication::PublicationIdentity,
        read_format,
        read_observation::ReadPort as _,
        transaction_scope::{TransactionIdentity, TransactionScope},
        writer_admission::{self, Admission, AdmissionKind},
        writer_bootstrap::BootstrapPlan,
        writer_gate::{self, GateName},
        TransactionLogError,
    },
    agent_log_storage::{legacy_append, summary::LogSummary},
    cleanup_admission,
    compared::rules::Compared,
    transaction_terminal::guarded::GuardedTerminal as _,
};

#[doc(hidden)]
pub mod rules;
use rules::{
    adoption_asked, adoption_step, checkpoint_fits, names_agent, AdoptionFacts, AdoptionStep,
    CarriedCheckpoint,
};

/// The admission and the staged source of one adoption.
pub struct Prepared {
    pub(super) admission: Admission,
    pub(super) bootstrap: BootstrapPlan,
}

/// Read the owner without a write that would block its renewal.
pub type RequireOwner<S> =
    for<'a> fn(&'a S, &'a AgentId, &'a mut ClientSession) -> BoxFuture<'a, Applied<()>>;

/// What the preflight of an adoption borrows from the application.
pub struct PreflightWork<S> {
    pub sequence_interrupt: SequenceInterrupt,
    pub validate_mutation: ValidateMutation,
    pub require_owner: RequireOwner<S>,
    pub validate_preconditions: ValidatePreconditions<S>,
    pub bind_domain: BindDomain<S>,
}

// formal: blocked — Name the operation whose delivery an entry reports. | layer2_core AgentLogKind | The event type has no specification here. | agent_log_adoption::only_a_delivery_names_its_operation
pub fn delivered_operation(kind: &AgentLogKind) -> Option<AgentOperationKind> {
    match kind {
        AgentLogKind::OperationDeliveryChanged { operation, .. } => Some(*operation),
        _ => None,
    }
}

// formal: core — Ask nothing of the database without a request, and always abort the preflight. | MongoDB driver | The original root repeats the validation with the actual publication. | agent_log_segments::conversation::adoption::rules::adoption_asked
pub async fn prepare<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    mutation: &AgentConversationMutation,
    checkpoint: Option<&AgentMessageCheckpoint>,
    adopts_segments: bool,
    work: &PreflightWork<A>,
) -> Result<Option<Prepared>, SandboxStoreError> {
    // The default path must issue exactly the original Mongo commands, not even
    // a gate lookup or an empty transaction. Existing v2 publication is separate.
    // Keep Stop on its current format through binding, write confirmation and
    // terminal observation. Optional migration can wait for another publication.
    if !adoption_asked(adopts_segments, &mutation.agent_logs, delivered_operation) {
        return Ok(None);
    }
    let mut session = store.client.start_session().await.map_err(driver)?;
    let mut scope = TransactionScope::start(&mut session)
        .await
        .map_err(driver)?;
    let result = selected(store, mutation, checkpoint, work, &mut scope).await;
    // Domain validation can write transactional fences. They must never escape
    // this preflight; the original root repeats them with the actual publication.
    scope.release().abort_guarded().await.map_err(driver)?;
    let Some((current, operation)) = result.map_err(preflight_error)? else {
        return Ok(None);
    };
    let (admission, bootstrap) =
        keyed::prepare(store, &current, &operation, Some(AdmissionKind::Activation)).await?;
    Ok(Some(Prepared {
        admission: admission.ok_or(SandboxStoreError::Conflict)?,
        bootstrap: bootstrap.ok_or(SandboxStoreError::Conflict)?,
    }))
}

// formal: core — Read the gate, the Agent, its pressure and the admission only as far as the decision needs them. | MongoDB transaction and domain validation | The domain functions validate the same publication that follows. Also decided by agent_log_segments::conversation::adoption::rules::names_agent, agent_log_segments::conversation::adoption::rules::checkpoint_fits. | agent_log_segments::conversation::adoption::rules::adoption_step
pub async fn selected<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    mutation: &AgentConversationMutation,
    checkpoint: Option<&AgentMessageCheckpoint>,
    work: &PreflightWork<A>,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
) -> Applied<Option<(Agent, PublicationIdentity)>> {
    let database = agent_database(store);
    let gate = writer_gate::read(&database, GateName::Segments, scope.session()).await?;
    let mut facts = AdoptionFacts {
        gate: gate.is_some(),
        segmented: None,
        selected: false,
        named: false,
        valid: None,
        pressed: None,
        admitted: None,
    };
    let (AdoptionStep::ReadAgent, Some(gate)) = (adoption_step(facts), gate) else {
        return Ok(None);
    };
    let row = read_agent_row(store, &mutation.agent.id, scope).await?;
    facts.segmented = Some(read_format(&row)?.is_some());
    let AdoptionStep::Validate = adoption_step(facts) else {
        return Ok(None);
    };
    let current = P::read_agent(&row)?;
    let sequenced = if checkpoint.is_none() {
        (work.sequence_interrupt)(&row, &current, mutation)
    } else {
        None
    };
    let mutation = sequenced.as_deref().unwrap_or(mutation);
    let (id, owner) = (current.id.as_str(), current.owner.as_str());
    facts.selected = gate.policy.selects(id, owner, &incarnation(&current));
    // An explicit cohort is an operator request for immediate conversion.
    // Percentage rollout must leave the two shared bootstrap slots available
    // for histories that are actually approaching a segment boundary.
    facts.named = names_agent(&gate.policy.agents, &gate.policy.owners, id, owner);
    let valid = (work.validate_mutation)(&current, current.conversation.last_seq, mutation);
    facts.valid = Some(valid.is_ok());
    match (adoption_step(facts), valid) {
        (AdoptionStep::Refuse, Err(error)) => return Err(error.into()),
        (AdoptionStep::Keep, _) => return Ok(None),
        _ => {}
    }
    let prepared = prepare_mutation(&row, &current, mutation, checkpoint)?;
    if adoption_step(facts) == AdoptionStep::Measure {
        let pressed =
            adoption_pressure::needs_segment(&row, &current, &prepared.logs, turn_log_document)?;
        facts.pressed = Some(pressed);
    }
    let effective = prepared.effective();
    let operation = identity(effective, false, checkpoint)?;
    // Closure preserves a finite, exact previously admitted operation only.
    if adoption_step(facts) == AdoptionStep::ReadAdmission {
        let admission =
            writer_admission::read(&database, &current, &operation, scope.session()).await?;
        facts.admitted = Some(admission.is_some());
    }
    let AdoptionStep::Adopt = adoption_step(facts) else {
        return Ok(None);
    };
    if !checkpoint_fits(checkpoint.map(|next| CarriedCheckpoint {
        agent: Compared {
            actual: next,
            expected: &effective.agent,
            equal: AgentMessageCheckpoint::matches,
        },
        entries: Compared {
            actual: &next.outcome.appended,
            expected: &prepared.logs,
            equal: <Vec<AgentLogEntry> as PartialEq>::eq,
        },
    })) {
        return Err(SandboxStoreError::Conflict.into());
    }
    // Preflight always aborts. Writing the owner here would block renewal
    // without fencing the later publication, which takes its own write fence.
    (work.require_owner)(store.application, &effective.agent.id, scope.session()).await?;
    (work.validate_preconditions)(store.application, &current, effective, scope.session()).await?;
    cleanup_admission::require(&row, &current, effective)?;
    let captured = capture::capture_transaction(store, &current, scope).await?;
    (work.bind_domain)(
        store.application,
        &current,
        captured.projection().latest_turn,
        effective,
        false,
        scope.session(),
    )
    .await?;
    Ok(Some((current, operation)))
}

// formal: no decision — Report the failed preflight without the driver's own text.
fn driver(_: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable("Agent log adoption preflight is unavailable".into())
}

// formal: blocked — Return a refusal unchanged and report a driver error as an unavailable preflight. | layer2_core SandboxStoreError and MongoDB driver | The error types have no specification here. | agent_log_adoption::a_failed_preflight_names_no_driver_error
pub fn preflight_error(error: TransactionLogError) -> SandboxStoreError {
    match error {
        TransactionLogError::Domain(error) => error,
        TransactionLogError::Driver(error) => driver(error),
    }
}

/// The summary of a legacy log for a settlement. The stale-turn proof budget
/// cannot authorize a full-log audit, so a missing summary is a conflict.
// formal: blocked — Read the trusted summary at the present head and refuse its absence. | MongoDB driver | The shared reader decides whether the stored summary is trusted. | agent_log_adoption::a_settlement_needs_the_trusted_summary
pub async fn settled_summary<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    current: &Agent,
    row: &Document,
    session: &mut ClientSession,
) -> Applied<LogSummary> {
    legacy_append::trusted_summary_at_head(store, current, row, session)
        .await?
        .ok_or_else(|| SandboxStoreError::Conflict.into())
}
