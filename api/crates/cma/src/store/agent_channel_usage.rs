//! Bounded Agent-side channel history. Callers must separately fence bridge
//! authority; this adapter never grants a binding access to the Agent.
use super::{
    resource_access::{fence_lineage, ReadError},
    sandbox_mongo::{
        commit_transaction, is_confirmed_body_retry, is_transient, read_record, start_transaction,
        CommitOutcome, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION, TRANSACTION_ATTEMPTS,
    },
};
use super::{
    sandbox_events::TransactionEventError, sandbox_usage::checkpoint::fence_runtime_usage,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::{
    sandbox::{
        channel_usage::*,
        store::{
            AgentChannelUsageSnapshot, AgentChannelUsageStore, Page, PageRequest, SandboxStoreError,
        },
    },
    AgentId,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

pub(super) use cma_gateway::channel_usage_records::UsageError;
use cma_gateway::channel_usage_records::{self as usage_records, ChannelUsageRecords};

#[path = "agent_channel_usage/commit_supervision.rs"]
mod reconciliation;

fn records(store: &MongoSandboxStore) -> ChannelUsageRecords<'_> {
    ChannelUsageRecords::new(
        &store.agent_channel_usage,
        &store.channel_usage_events,
        DOCUMENT_SCHEMA_VERSION,
        read_record,
        read_record,
    )
}

fn event_document(event: &ChannelUsageEvent) -> Result<Document, SandboxStoreError> {
    usage_records::event_document(event, DOCUMENT_SCHEMA_VERSION)
}

fn state_document(stored: &StoredAgentChannelUsage) -> Result<Document, SandboxStoreError> {
    usage_records::state_document(stored, DOCUMENT_SCHEMA_VERSION)
}

pub(super) fn read_event(document: &Document) -> Result<ChannelUsageEvent, SandboxStoreError> {
    usage_records::read_event(document, DOCUMENT_SCHEMA_VERSION, read_record)
}

pub(super) fn read_state(
    document: &Document,
) -> Result<StoredAgentChannelUsage, SandboxStoreError> {
    usage_records::read_state(document, DOCUMENT_SCHEMA_VERSION, read_record)
}

pub(super) async fn ensure_indexes(
    collection: &mongodb::Collection<Document>,
) -> Result<(), layer2_core::StoreError> {
    super::schema::startup_indexes(collection, usage_records::event_indexes())
        .await
        .map_err(|_| {
            layer2_core::StoreError::Unavailable("create channel usage history indexes".into())
        })
}

pub(super) async fn read_inventory_snapshot(
    store: &MongoSandboxStore,
    id: &AgentId,
    session: &mut ClientSession,
) -> Result<AgentChannelUsageSnapshot, UsageError> {
    let provenance = crate::store::agent_provenance::read_snapshot(store, id, session).await?;
    let state = match records(store)
        .read_retained_state(id, session, false)
        .await?
    {
        Some(stored) => stored.state,
        None => AgentChannelUsageState::empty(provenance.creation_provenance(id)?),
    };
    let snapshot = AgentChannelUsageSnapshot {
        provenance,
        state,
        task_status: Default::default(),
    };
    snapshot.validate(id)?;
    Ok(snapshot)
}

impl From<ReadError> for UsageError {
    fn from(value: ReadError) -> Self {
        use layer2_core::resource_access::ResourceAccessStoreError;
        match value {
            ReadError::Driver(error) => Self::Driver(error),
            ReadError::Domain(ResourceAccessStoreError::NotFound) => {
                Self::Domain(SandboxStoreError::NotFound)
            }
            ReadError::Domain(ResourceAccessStoreError::Conflict) => {
                Self::Domain(SandboxStoreError::Conflict)
            }
            ReadError::Domain(_) => Self::Domain(SandboxStoreError::Corrupt(
                "channel usage lineage is invalid".into(),
            )),
        }
    }
}
fn unavailable() -> SandboxStoreError {
    SandboxStoreError::Unavailable("channel usage store is unavailable".into())
}
fn map_error(error: UsageError) -> SandboxStoreError {
    match error {
        UsageError::Domain(error) => error,
        UsageError::Driver(_) => unavailable(),
    }
}

#[async_trait::async_trait]
impl AgentChannelUsageStore for MongoSandboxStore {
    async fn agent_channel_usage_snapshot(
        &self,
        id: &AgentId,
    ) -> Result<AgentChannelUsageSnapshot, SandboxStoreError> {
        for _ in 0..TRANSACTION_ATTEMPTS {
            let mut session = match begin(self).await {
                Ok(session) => session,
                // A known-aborted start (including the work fence) retries
                // from a fresh transaction under the same bounded budget.
                Err(error) if known_abort(&error) => continue,
                Err(_) => return Err(unavailable()),
            };
            let result = read_inventory_snapshot(self, id, &mut session).await;
            let _ = session.abort_guarded().await;
            match result {
                Ok(snapshot) => return Ok(snapshot),
                Err(UsageError::Driver(error)) if is_transient(&error) => continue,
                Err(error) => return Err(map_error(error)),
            }
        }
        Err(unavailable())
    }

    async fn record_agent_channel_usage(
        &self,
        request: ChannelUsageMutation,
    ) -> Result<ChannelUsageEvent, SandboxStoreError> {
        request.validate()?;
        for _ in 0..TRANSACTION_ATTEMPTS {
            let mut session = match begin(self).await {
                Ok(session) => session,
                // A known-aborted start (including the work fence) retries
                // from a fresh transaction under the same bounded budget.
                Err(error) if known_abort(&error) => continue,
                Err(_) => return Err(unavailable()),
            };
            let applied = apply_with_runtime_generation(self, &request, None, &mut session).await;
            let (event, replay) = match applied {
                Ok(result) => result,
                Err(UsageError::Driver(error)) if is_confirmed_body_retry(&error) => {
                    let _ = session.abort_guarded().await;
                    continue;
                }
                Err(error) => {
                    let _ = session.abort_guarded().await;
                    return Err(map_error(error));
                }
            };
            if replay {
                let _ = session.abort_guarded().await;
                return Ok(event);
            }
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => return Ok(event),
                CommitOutcome::Retry(_) => continue,
                CommitOutcome::Unknown(_) => {
                    return reconciliation::verify(self, &request, event, session.operation_time())
                        .await;
                }
                CommitOutcome::Failed(_) => return Err(unavailable()),
            }
        }
        Err(unavailable())
    }

    async fn agent_channel_usage_history(
        &self,
        id: &AgentId,
        page: &PageRequest,
    ) -> Result<(AgentChannelUsageSnapshot, Page<ChannelUsageEvent>), SandboxStoreError> {
        layer2_core::sandbox::store::channel_usage_cursor(page)?;
        for _ in 0..TRANSACTION_ATTEMPTS {
            let mut session = match begin(self).await {
                Ok(session) => session,
                // A known-aborted start (including the work fence) retries
                // from a fresh transaction under the same bounded budget.
                Err(error) if known_abort(&error) => continue,
                Err(_) => return Err(unavailable()),
            };
            let result = async {
                let snapshot = read_inventory_snapshot(self, id, &mut session).await?;
                let history = records(self)
                    .read_history(&snapshot, page, &mut session)
                    .await?;
                Ok((snapshot, history))
            }
            .await;
            let _ = session.abort_guarded().await;
            match result {
                Ok(result) => return Ok(result),
                Err(UsageError::Driver(error)) if is_transient(&error) => continue,
                Err(error) => return Err(map_error(error)),
            }
        }
        Err(unavailable())
    }
}

/// Unknown outcome dominates a transient label: only a known abort retries.
fn known_abort(error: &mongodb::error::Error) -> bool {
    !error.contains_label(mongodb::error::UNKNOWN_TRANSACTION_COMMIT_RESULT) && is_transient(error)
}

async fn begin(store: &MongoSandboxStore) -> Result<ClientSession, mongodb::error::Error> {
    let mut session = store.client.start_session().await?;
    start_transaction(&mut session).await?;
    Ok(session)
}

#[cfg(test)]
pub(super) async fn apply(
    store: &MongoSandboxStore,
    request: &ChannelUsageMutation,
    session: &mut ClientSession,
) -> Result<(ChannelUsageEvent, bool), UsageError> {
    apply_with_runtime_generation(store, request, None, session).await
}

/// Commit channel usage with the originating transaction and captured generation.
/// Management mutations have policy and lineage authority in the same session.
pub(super) async fn apply_with_runtime_generation(
    store: &MongoSandboxStore,
    request: &ChannelUsageMutation,
    captured_generation: Option<u64>,
    session: &mut ClientSession,
) -> Result<(ChannelUsageEvent, bool), UsageError> {
    let id = &request.creation.agent_id;
    if matches!(request.change, ChannelUsageChange::Use { .. }) && captured_generation.is_none() {
        return Err(SandboxStoreError::Conflict.into());
    }
    let current = read_inventory_snapshot(store, id, session).await?;
    request.require_current(&current.provenance)?;
    if let Some(generation) = captured_generation {
        let lineage = &current.provenance.resource.lineage;
        let agent = lineage.agent.as_ref().ok_or(SandboxStoreError::NotFound)?;
        if agent.conversation.runtime_generation != Some(generation)
            || lineage
                .sandbox
                .runtime
                .as_ref()
                .and_then(|runtime| runtime.provision_generation)
                != Some(generation)
        {
            tracing::debug!(agent_id = %id, runtime_generation = generation, "channel usage superseded");
            return Err(SandboxStoreError::Conflict.into());
        }
        for (collection, resource_id) in [
            (&store.sandboxes, lineage.sandbox.id.as_str()),
            (&store.agents, id.as_str()),
        ] {
            if !fence_runtime_usage(collection, session, resource_id, generation)
                .await
                .map_err(|error| match error {
                    TransactionEventError::Driver(error) => UsageError::Driver(error),
                    TransactionEventError::Domain(error) => UsageError::Domain(error),
                })?
            {
                tracing::debug!(
                    resource_id,
                    runtime_generation = generation,
                    "channel usage superseded"
                );
                return Err(SandboxStoreError::Conflict.into());
            }
        }
    }
    if let Some(row) = store
        .channel_usage_events
        .find_one(doc! {"_id":request.operation_id()})
        .session(&mut *session)
        .await?
    {
        return Ok((request.replay(read_event(&row)?)?, true));
    }
    let binding = request.change.introduced_binding();
    if let Some(binding) = binding {
        if store
            .channel_usage_events
            .find_one(doc! {"binding_id":&binding.binding_id})
            .session(&mut *session)
            .await?
            .is_some()
        {
            return Err(SandboxStoreError::Conflict.into());
        }
    }
    let predecessor = match binding.and_then(|binding| binding.previous_binding_id.as_ref()) {
        Some(previous) => {
            let row = store
                .channel_usage_events
                .find_one(doc! {"$or":[
                    {"binding_id":previous},
                    {"record.predecessor.binding_id":previous,"record.change.kind":"use"}
                ]})
                .session(&mut *session)
                .await?
                .ok_or(SandboxStoreError::Conflict)?;
            let event = read_event(&row)?;
            Some(
                event
                    .change
                    .introduced_binding()
                    .or_else(|| {
                        matches!(event.change, ChannelUsageChange::Use { .. })
                            .then_some(event.predecessor.as_ref())
                            .flatten()
                    })
                    .filter(|binding| &binding.binding_id == previous)
                    .ok_or_else(|| {
                        SandboxStoreError::Corrupt("channel binding index changed".into())
                    })?
                    .clone(),
            )
        }
        None => None,
    };
    let event = plan_channel_usage(request, &current.provenance, &current.state, predecessor)?;
    fence_lineage(store, &current.provenance.resource, session).await?;
    store
        .channel_usage_events
        .insert_one(event_document(&event)?)
        .session(&mut *session)
        .await?;
    let next = StoredAgentChannelUsage {
        state: event.after.clone(),
        latest_event_digest: event.digest(),
    };
    let document = state_document(&next)?;
    if current.state.revision == 0 {
        store
            .agent_channel_usage
            .insert_one(document)
            .session(session)
            .await?;
    } else {
        let result = store
            .agent_channel_usage
            .replace_one(
                doc! {"_id":id.as_str(),"revision":current.state.revision as i64},
                document,
            )
            .session(session)
            .await?;
        if result.matched_count != 1 {
            return Err(SandboxStoreError::Conflict.into());
        }
    }
    Ok((event, false))
}

#[cfg(test)]
pub(super) async fn exercise_observed_use(
    store: &MongoSandboxStore,
    request: &ChannelUsageMutation,
) -> layer2_core::sandbox::Agent {
    let id = &request.creation.agent_id;
    let snapshot = store.agent_channel_usage_snapshot(id).await.unwrap();
    store.sandboxes.update_one(doc! {"_id":request.creation.sandbox_id.as_str()}, doc! {"$set":{
        "runtime_generation":2_i64, "runtime_version":"fixture-image",
        "record.lifecycle.runtime_generation_high_water":2_i64,
        "record.runtime":{"runtime_id":"fixture-runtime","runtime_version":"fixture-image", "provision_generation":2_i64,"bound_at":&request.at},
    }}).await.unwrap();
    let agent_filter = doc! {"_id":id.as_str()};
    store
        .agents
        .update_one(
            agent_filter.clone(),
            doc! {"$set":{
                "runtime_generation":1_i64,
                "record.conversation.runtime_generation":1_i64,
                "record.conversation.conversation_id":"fixture-conversation",
            }},
        )
        .await
        .unwrap();
    assert!(matches!(
        store.record_agent_channel_usage(request.clone()).await,
        Err(SandboxStoreError::Conflict)
    ));

    let mut session = store.client.start_session().await.unwrap();
    // The parent has advanced beyond generation 1, and the Agent has not
    // attached to generation 2 yet.
    for stale_generation in [1, 2] {
        start_transaction(&mut session).await.unwrap();
        let result =
            apply_with_runtime_generation(store, request, Some(stale_generation), &mut session)
                .await;
        assert!(
            matches!(result, Err(UsageError::Domain(SandboxStoreError::Conflict))),
            "{result:?}"
        );
        session.abort_transaction().await.unwrap();
    }
    store
        .agents
        .update_one(
            agent_filter.clone(),
            doc! {
                "$set":{"record.conversation.runtime_generation":2_i64},
                "$unset":{"runtime_generation":""},
            },
        )
        .await
        .unwrap();
    start_transaction(&mut session).await.unwrap();
    assert!(matches!(
        apply_with_runtime_generation(store, request, Some(2), &mut session).await,
        Err(UsageError::Domain(SandboxStoreError::Conflict))
    ));
    session.abort_transaction().await.unwrap();
    store
        .agents
        .update_one(agent_filter, doc! {"$set":{"runtime_generation":2_i64}})
        .await
        .unwrap();
    start_transaction(&mut session).await.unwrap();
    assert!(matches!(
        apply_with_runtime_generation(store, request, Some(1), &mut session).await,
        Err(UsageError::Domain(SandboxStoreError::Conflict))
    ));
    session.abort_transaction().await.unwrap();
    let replacement = store.agent_channel_usage_snapshot(id).await.unwrap();
    assert_eq!(replacement.state, snapshot.state);
    assert_eq!(
        store
            .channel_usage_events
            .count_documents(doc! {"_id":request.operation_id()})
            .await
            .unwrap(),
        0
    );

    start_transaction(&mut session).await.unwrap();
    let (_, replay) = apply_with_runtime_generation(store, request, Some(2), &mut session)
        .await
        .unwrap();
    assert!(!replay);
    session.commit_transaction().await.unwrap();
    replacement.provenance.resource.lineage.agent.unwrap()
}
