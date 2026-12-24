use super::*;
use crate::store::sandbox_mongo::{read_record, record_bson, DOCUMENT_SCHEMA_VERSION};
use layer2_core::sandbox::store::{channel_usage_cursor, channel_usage_page};
use mongodb::{
    options::{IndexOptions, ReadConcern},
    Collection, IndexModel,
};

mod to_cma_auth;
use to_cma_auth::corrupt;
pub(in crate::store) use to_cma_auth::read_event;
pub(in crate::store) use to_cma_auth::read_state;
pub(super) use to_cma_auth::state_document;
mod to_cma_core_store;
pub(in crate::store) use to_cma_core_store::ensure_indexes;

pub(super) fn event_document(event: &ChannelUsageEvent) -> Result<Document, SandboxStoreError> {
    event.validate()?;
    let mut document = doc! {
        "_id":&event.operation_id, "document_schema_version":DOCUMENT_SCHEMA_VERSION,
        "agent_id":event.after.creation.agent_id.as_str(), "revision":event.after.revision as i64,
        "digest":event.digest(), "record":record_bson(event).map_err(|_| corrupt())?,
    };
    if let Some(binding) = event.change.introduced_binding() {
        document.insert("binding_id", &binding.binding_id);
    }
    Ok(document)
}

pub(in crate::store) async fn read_snapshot(
    store: &MongoSandboxStore,
    id: &AgentId,
    session: &mut ClientSession,
) -> Result<AgentChannelUsageSnapshot, UsageError> {
    let provenance = crate::store::agent_provenance::read_snapshot(store, id, session).await?;
    let state = match read_retained_state(store, id, session, false).await? {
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

/// History belongs to its original Agent incarnation, even after removal.
/// Reading it supplies no current resource access or dispatch authority.
pub(super) async fn read_retained_state(
    store: &MongoSandboxStore,
    id: &AgentId,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Option<StoredAgentChannelUsage>, UsageError> {
    // Snapshot sessions add atClusterTime without overriding an inherited
    // majority level in the driver. Each read must select snapshot explicitly;
    // transaction callers leave their concern to start_transaction instead.
    let query = store.agent_channel_usage.find_one(doc! {"_id":id.as_str()});
    let query = if snapshot {
        query.read_concern(ReadConcern::snapshot())
    } else {
        query
    };
    let stored = query
        .session(&mut *session)
        .await?
        .as_ref()
        .map(read_state)
        .transpose()?;
    let query = store
        .channel_usage_events
        .find_one(doc! {"agent_id":id.as_str()})
        .sort(doc! {"revision":-1});
    let query = if snapshot {
        query.read_concern(ReadConcern::snapshot())
    } else {
        query
    };
    let latest = query
        .session(session)
        .await?
        .as_ref()
        .map(read_event)
        .transpose()?;
    match (stored, latest) {
        (Some(stored), Some(latest)) => {
            stored.validate_latest(&latest)?;
            if &stored.state.creation.agent_id != id {
                return Err(corrupt().into());
            }
            Ok(Some(stored))
        }
        (None, None) => Ok(None),
        _ => Err(corrupt().into()),
    }
}

pub(super) async fn read_history(
    store: &MongoSandboxStore,
    id: &AgentId,
    page: &PageRequest,
    session: &mut ClientSession,
) -> Result<(AgentChannelUsageSnapshot, Page<ChannelUsageEvent>), UsageError> {
    let cursor = channel_usage_cursor(page)?;
    let snapshot = read_snapshot(store, id, session).await?;
    let preceding = if cursor == 0 {
        None
    } else {
        store
            .channel_usage_events
            .find_one(doc! {"agent_id":id.as_str(),"revision":cursor as i64})
            .session(&mut *session)
            .await?
            .as_ref()
            .map(read_event)
            .transpose()?
    };
    let mut rows = store
        .channel_usage_events
        .find(doc! {"agent_id":id.as_str(),"revision":{"$gt":cursor as i64}})
        .sort(doc! {"revision":1})
        .limit(i64::from(page.limit) + 1)
        .session(&mut *session)
        .await?;
    let mut events = Vec::new();
    while rows.advance(&mut *session).await? {
        events.push(read_event(&rows.deserialize_current()?)?);
    }
    let page = channel_usage_page(&snapshot, page, preceding.as_ref(), events)?;
    Ok((snapshot, page))
}
