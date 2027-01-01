//! Prepare optional adoption before the original publication transaction.
//! Closed/absent gates leave the legacy writer and its BSON bytes unchanged.
use super::*;
use crate::store::agent_log_segments::{
    incarnation,
    writer_admission::{self, Admission, AdmissionKind},
    writer_bootstrap::BootstrapPlan,
    writer_gate::{self, GateName},
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::sandbox::{AgentLogKind, AgentOperationKind};

use cma_core_store::agent_log_segments::adoption_pressure;

impl MongoSandboxStore {
    /// A process-local dispatch switch, never authority to admit a publication.
    pub(crate) fn with_segment_adoption_enabled(mut self, enabled: bool) -> Self {
        self.segment_adoption_enabled = enabled;
        self
    }
}

pub(in crate::store) struct Prepared {
    pub(super) admission: Admission,
    pub(super) bootstrap: BootstrapPlan,
}

pub(in crate::store) async fn prepare(
    store: &MongoSandboxStore,
    mutation: &AgentConversationMutation,
    checkpoint: Option<&AgentMessageCheckpoint>,
) -> Result<Option<Prepared>, SandboxStoreError> {
    // The default path must issue exactly the original Mongo commands, not even
    // a gate lookup or an empty transaction. Existing v2 publication is separate.
    // Keep Stop on its current format through binding, write confirmation and
    // terminal observation. Optional migration can wait for another publication.
    if !store.segment_adoption_enabled
        || mutation.agent_logs.iter().any(|log| {
            matches!(
                log,
                AgentLogKind::OperationDeliveryChanged {
                    operation: AgentOperationKind::Interrupt,
                    ..
                }
            )
        })
    {
        return Ok(None);
    }
    let mut session = store.client.start_session().await.map_err(driver)?;
    let mut scope = TransactionScope::start(&mut session)
        .await
        .map_err(driver)?;
    let result = selected(store, mutation, checkpoint, &mut scope).await;
    // Domain validation can write transactional fences. They must never escape
    // this preflight; the original root repeats them with the actual publication.
    scope.release().abort_guarded().await.map_err(driver)?;
    let Some((current, operation)) = result.map_err(domain_error)? else {
        return Ok(None);
    };
    let (admission, bootstrap) = crate::store::agent_log::keyed::preparation::prepare(
        store,
        &current,
        &operation,
        Some(AdmissionKind::Activation),
    )
    .await?;
    Ok(Some(Prepared {
        admission: admission.ok_or(SandboxStoreError::Conflict)?,
        bootstrap: bootstrap.ok_or(SandboxStoreError::Conflict)?,
    }))
}

// formal: open — The cohort policy and needs_segment select the log format. Joining a named cohort, the percentage and the pressure is not yet a checked rule.
pub(in crate::store) async fn selected(
    store: &MongoSandboxStore,
    mutation: &AgentConversationMutation,
    checkpoint: Option<&AgentMessageCheckpoint>,
    scope: &mut TransactionScope<'_>,
) -> Result<Option<(Agent, publication::PublicationIdentity)>, ApplyError> {
    let database = store.client.database(&store.agents.namespace().db);
    let Some(gate) = writer_gate::read(&database, GateName::Segments, scope.session()).await?
    else {
        return Ok(None);
    };
    let row = scope
        .find_one(&store.agents, doc! {"_id":mutation.agent.id.as_str()})
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    if read_format(&row).map_err(ApplyError::Domain)?.is_some() {
        return Ok(None);
    }
    let current = read_agent(&row).map_err(ApplyError::Domain)?;
    let sequenced = if checkpoint.is_none() {
        crate::store::cancel_output_revisions::sequence_interrupt(&row, &current, mutation)
    } else {
        None
    };
    let mutation = sequenced.as_deref().unwrap_or(mutation);
    let selected = gate.policy.selects(
        current.id.as_str(),
        current.owner.as_str(),
        &incarnation(&current),
    );
    if let Err(error) = domain::validate_mutation(&current, current.conversation.last_seq, mutation)
    {
        return if selected {
            Err(ApplyError::Domain(error))
        } else {
            Ok(None)
        };
    }
    let prepared = prepare_mutation(&row, &current, mutation, checkpoint)?;
    // An explicit cohort is an operator request for immediate conversion.
    // Percentage rollout must leave the two shared bootstrap slots available
    // for histories that are actually approaching a segment boundary.
    let selected = selected
        && (gate
            .policy
            .agents
            .iter()
            .any(|id| id == current.id.as_str())
            || gate
                .policy
                .owners
                .iter()
                .any(|id| id == current.owner.as_str())
            || adoption_pressure::needs_segment(
                &row,
                &current,
                &prepared.logs,
                cma_core_store::agent_log_codec::turn_log_document,
            )
            .map_err(ApplyError::Domain)?);
    let effective = prepared.effective();
    let operation = identity(effective, false, checkpoint)?;
    // Closure preserves a finite, exact previously admitted operation only.
    if !selected
        && writer_admission::read(&database, &current, &operation, scope.session())
            .await?
            .is_none()
    {
        return Ok(None);
    }
    if checkpoint.is_some_and(|next| {
        !next.matches(&effective.agent) || next.outcome.appended != prepared.logs
    }) {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    // Preflight always aborts. Writing the owner here would block renewal
    // without fencing the later publication, which takes its own write fence.
    store
        .require_agent_owner_in_session(&effective.agent.id, scope.session())
        .await?;
    domain::publication::validate_preconditions(store, &current, effective, scope.session())
        .await?;
    domain::publication::require_cleanup(&row, &current, effective)?;
    let captured = capture::capture_transaction(store, &current, scope).await?;
    domain::publication::bind_domain(
        store,
        &current,
        captured.projection().latest_turn,
        effective,
        false,
        scope.session(),
    )
    .await?;
    Ok(Some((current, operation)))
}

fn driver(_: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable("Agent log adoption preflight is unavailable".into())
}

fn domain_error(error: ApplyError) -> SandboxStoreError {
    match error {
        ApplyError::Domain(error) => error,
        ApplyError::Driver(error) => driver(error),
    }
}

pub(in crate::store) fn prepare_boxed<'a>(
    store: &'a MongoSandboxStore,
    mutation: &'a AgentConversationMutation,
    checkpoint: Option<&'a AgentMessageCheckpoint>,
) -> futures_util::future::BoxFuture<'a, Result<Option<Prepared>, SandboxStoreError>> {
    Box::pin(prepare(store, mutation, checkpoint))
}

pub(in crate::store) fn publication_summary_boxed<'a>(
    at_head: bool,
    store: &'a MongoSandboxStore,
    current: &'a Agent,
    current_row: &'a mongodb::bson::Document,
    caller: crate::store::agent_log_telemetry::ScanCaller,
    session: &'a mut mongodb::ClientSession,
) -> futures_util::future::BoxFuture<
    'a,
    Result<
        crate::store::agent_log_integrity::LogSummary,
        crate::store::agent_log_integrity::TransactionLogError,
    >,
> {
    use crate::store::agent_log_integrity as integrity;
    if at_head {
        // The stale-turn proof budget cannot authorize a full-log audit.
        Box::pin(async move {
            integrity::trusted_summary_at_head(store, current, current_row, session)
                .await?
                .ok_or_else(|| SandboxStoreError::Conflict.into())
        })
    } else {
        Box::pin(integrity::publication_summary(
            caller,
            store,
            current,
            current_row,
            session,
        ))
    }
}

pub(in crate::store) fn bind_domain_boxed<'a>(
    store: &'a MongoSandboxStore,
    current: &'a Agent,
    latest_turn: Option<u64>,
    mutation: &'a AgentConversationMutation,
    capacity: bool,
    session: &'a mut mongodb::ClientSession,
) -> futures_util::future::BoxFuture<
    'a,
    Result<Option<layer2_core::sandbox::agent_io::CommandDispatch>, ApplyError>,
> {
    Box::pin(
        crate::store::agent_conversation_store::publication::bind_domain(
            store,
            current,
            latest_turn,
            mutation,
            capacity,
            session,
        ),
    )
}

pub(in crate::store) fn apply_boxed<'a, 'session>(
    source: super::PublicationSource<'a>,
    store: &'a MongoSandboxStore,
    mutation: &'a AgentConversationMutation,
    capacity: Option<&'a super::AgentConversationCapacitySettlement>,
    checkpoint: Option<&'a super::AgentMessageCheckpoint>,
    adoption: Option<&'a Prepared>,
    scope: &'a mut TransactionScope<'session>,
) -> futures_util::future::BoxFuture<'a, Result<super::ConversationReceipt, ApplyError>> {
    Box::pin(super::apply(
        source, store, mutation, capacity, checkpoint, adoption, scope,
    ))
}
