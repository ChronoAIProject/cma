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
    if !store.segment_adoption_enabled {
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

async fn selected(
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
    domain::publication::before(store, &current, effective, scope.session()).await?;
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

pub(in crate::store) fn scan_complete_log_boxed<'a>(
    caller: crate::store::agent_log_telemetry::ScanCaller,
    store: &'a MongoSandboxStore,
    agent_id: &'a layer2_core::AgentId,
    expected_last_seq: u64,
    session: &'a mut mongodb::ClientSession,
    entries: &'a mut Vec<layer2_core::sandbox::AgentLogEntry>,
) -> futures_util::future::BoxFuture<
    'a,
    Result<
        crate::store::agent_log_integrity::LogSummary,
        crate::store::agent_log_integrity::TransactionLogError,
    >,
> {
    Box::pin(crate::store::agent_log::scan_complete_log_with_session(
        caller,
        store,
        agent_id,
        expected_last_seq,
        session,
        |entry| {
            entries.push(entry);
            Ok(())
        },
    ))
}

pub(in crate::store) fn trusted_summary_boxed<'a>(
    at_head: bool,
    store: &'a MongoSandboxStore,
    current: &'a Agent,
    current_row: &'a mongodb::bson::Document,
    caller: crate::store::agent_log_telemetry::ScanCaller,
    session: &'a mut mongodb::ClientSession,
) -> futures_util::future::BoxFuture<
    'a,
    Result<
        Option<crate::store::agent_log_integrity::LogSummary>,
        crate::store::agent_log_integrity::TransactionLogError,
    >,
> {
    if at_head {
        Box::pin(crate::store::agent_log_integrity::trusted_summary_at_head(
            store,
            current,
            current_row,
            session,
        ))
    } else {
        Box::pin(crate::store::agent_log_integrity::trusted_summary(
            store,
            current,
            current_row,
            caller,
            session,
            false,
        ))
    }
}

pub(in crate::store) fn audit_checkpoint_boxed<'a>(
    store: &'a MongoSandboxStore,
    current: &'a Agent,
    entries: &'a [layer2_core::sandbox::AgentLogEntry],
    session: &'a mut mongodb::ClientSession,
) -> futures_util::future::BoxFuture<
    'a,
    Result<
        crate::store::agent_log_integrity::SemanticCheckpoint,
        crate::store::agent_log_integrity::TransactionLogError,
    >,
> {
    Box::pin(crate::store::agent_log_integrity::audit_checkpoint(
        store, current, entries, session,
    ))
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
    source: super::PublicationSource,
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
