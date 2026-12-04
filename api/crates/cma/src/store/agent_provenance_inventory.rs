use crate::store::transaction_terminal::GuardedTerminal as _;
use std::time::Duration;

use layer2_core::resource_access::{ResourceAccessStoreError, ResourceOwner};
use layer2_core::sandbox::store::{
    AgentChannelUsageSnapshot, AgentProvenanceInventoryStore, AgentProvenanceOmission, PageRequest,
    PersonalAgentProvenanceScan, SandboxStoreError,
};
use layer2_core::sandbox::AgentListQuery;
use mongodb::{bson::doc, ClientSession};

use super::{
    agents::read_agent,
    resource_access::{
        personal_inventory::provenance, read_agent_inventory, read_shared_agent_inventory,
        ReadError,
    },
    sandbox_mongo::{
        is_transient, record_bson, start_transaction, MongoSandboxStore, RESOURCE_POLICIES,
        TRANSACTION_ATTEMPTS,
    },
};

mod personal_batch;

#[async_trait::async_trait]
impl AgentProvenanceInventoryStore for MongoSandboxStore {
    async fn scan_agent_provenance_inventory(
        &self,
        scope: &ResourceOwner,
        query: &AgentListQuery,
        page: &PageRequest,
    ) -> Result<Vec<AgentChannelUsageSnapshot>, SandboxStoreError> {
        PageRequest::new(page.limit, page.cursor.clone())?;
        if self.resource_list_batch_reads {
            if let ResourceOwner::Person { subject } = scope {
                let result = personal_batch::read(self, subject, query, page).await?;
                if !result.omitted.is_empty() {
                    return Err(SandboxStoreError::Corrupt("Agent Sandbox is absent".into()));
                }
                return Ok(result.complete);
            }
        }
        for _ in 0..TRANSACTION_ATTEMPTS {
            let mut session = self
                .client
                .start_session()
                .await
                .map_err(|_| unavailable())?;
            start_transaction(&mut session)
                .await
                .map_err(|_| unavailable())?;
            let result = scan(self, scope, query, page, &mut session).await;
            let _ = session.abort_guarded().await;
            match result {
                Ok(rows) => return Ok(rows),
                Err(ReadError::Driver(error)) if is_transient(&error) => continue,
                Err(ReadError::Driver(_)) => return Err(unavailable()),
                Err(ReadError::Domain(error)) => {
                    return Err(SandboxStoreError::Corrupt(error.to_string()))
                }
            }
        }
        Err(unavailable())
    }

    async fn scan_personal_agent_provenance_inventory(
        &self,
        owner: &layer2_core::SubjectId,
        query: &AgentListQuery,
        page: &PageRequest,
    ) -> Result<PersonalAgentProvenanceScan, SandboxStoreError> {
        PageRequest::new(page.limit, page.cursor.clone())?;
        if self.resource_list_batch_reads {
            return personal_batch::read(self, owner, query, page).await;
        }
        for _ in 0..TRANSACTION_ATTEMPTS {
            let mut session = self
                .client
                .start_session()
                .await
                .map_err(|_| unavailable())?;
            start_transaction(&mut session)
                .await
                .map_err(|_| unavailable())?;
            let result = scan_personal(self, owner, query, page, &mut session).await;
            let _ = session.abort_guarded().await;
            match result {
                Ok(scan) => return Ok(scan),
                Err(ReadError::Driver(error)) if is_transient(&error) => continue,
                Err(
                    ReadError::Driver(_) | ReadError::Domain(ResourceAccessStoreError::Unavailable),
                ) => return Err(unavailable()),
                Err(ReadError::Domain(ResourceAccessStoreError::Conflict)) => {
                    return Err(SandboxStoreError::Conflict)
                }
                Err(ReadError::Domain(error)) => {
                    return Err(SandboxStoreError::Corrupt(error.to_string()))
                }
            }
        }
        Err(unavailable())
    }

    async fn revalidate_personal_agent_provenance_omissions(
        &self,
        omitted: &[AgentProvenanceOmission],
        scan_limit: u16,
    ) -> Result<(), ResourceAccessStoreError> {
        provenance::revalidate(self, omitted, scan_limit).await
    }
    async fn scan_shared_agent_provenance_inventory(
        &self,
        recipient: &layer2_core::SubjectId,
        organizations: &[layer2_core::SubjectId],
        query: &AgentListQuery,
        page: &PageRequest,
    ) -> Result<Vec<AgentChannelUsageSnapshot>, SandboxStoreError> {
        PageRequest::new(page.limit, page.cursor.clone())?;
        for _ in 0..TRANSACTION_ATTEMPTS {
            let mut session = self
                .client
                .start_session()
                .await
                .map_err(|_| unavailable())?;
            start_transaction(&mut session)
                .await
                .map_err(|_| unavailable())?;
            let result = async {
                let candidates = read_shared_agent_inventory(
                    self,
                    recipient,
                    organizations,
                    query,
                    page,
                    &mut session,
                )
                .await?;
                let mut rows = Vec::with_capacity(candidates.len());
                for candidate in candidates {
                    let id = candidate
                        .lineage
                        .agent
                        .ok_or(ResourceAccessStoreError::Corrupt)?
                        .id;
                    rows.push(read_snapshot(self, &id, &mut session).await?);
                }
                read_statuses(self, &mut rows, &mut session).await?;
                Ok::<_, ReadError>(rows)
            }
            .await;
            let _ = session.abort_guarded().await;
            match result {
                Ok(rows) => return Ok(rows),
                Err(ReadError::Driver(error)) if is_transient(&error) => continue,
                Err(ReadError::Driver(_)) => return Err(unavailable()),
                Err(ReadError::Domain(error)) => {
                    return Err(SandboxStoreError::Corrupt(error.to_string()))
                }
            }
        }
        Err(unavailable())
    }
}

async fn scan_personal(
    store: &MongoSandboxStore,
    owner: &layer2_core::SubjectId,
    query: &AgentListQuery,
    page: &PageRequest,
    session: &mut ClientSession,
) -> Result<PersonalAgentProvenanceScan, ReadError> {
    let mut result = PersonalAgentProvenanceScan::default();
    let selected = select_personal(store, owner, query, page, session).await?;
    for agent in selected {
        match read_snapshot(store, &agent.id, session).await {
            Ok(row) => {
                if row.provenance.resource.lineage.agent.as_ref() != Some(&agent) {
                    return Err(ResourceAccessStoreError::Conflict.into());
                }
                result.complete.push(row);
            }
            Err(ReadError::Domain(ResourceAccessStoreError::Corrupt)) => {
                result
                    .omitted
                    .push(provenance::transaction_omission(store, agent, session).await?);
            }
            Err(error) => return Err(error),
        }
    }
    read_statuses(store, &mut result.complete, session).await?;
    Ok(result)
}

async fn select_personal(
    store: &MongoSandboxStore,
    owner: &layer2_core::SubjectId,
    query: &AgentListQuery,
    page: &PageRequest,
    session: &mut ClientSession,
) -> Result<Vec<layer2_core::sandbox::Agent>, ReadError> {
    let mut cursor = store
        .agents
        .aggregate(personal_selection(owner, query, page)?)
        .max_time(Duration::from_secs(10))
        .session(&mut *session)
        .await?;
    let mut agents = Vec::new();
    while cursor.advance(&mut *session).await? {
        agents.push(
            read_agent(&cursor.deserialize_current()?)
                .map_err(|_| ResourceAccessStoreError::Corrupt)?,
        );
    }
    Ok(agents)
}

async fn scan(
    store: &MongoSandboxStore,
    scope: &ResourceOwner,
    query: &AgentListQuery,
    page: &PageRequest,
    session: &mut ClientSession,
) -> Result<Vec<AgentChannelUsageSnapshot>, ReadError> {
    let mut ids = Vec::new();
    match scope {
        ResourceOwner::Organization { subject } => {
            for snapshot in read_agent_inventory(store, subject, query, page, session).await? {
                ids.push(
                    snapshot
                        .lineage
                        .agent
                        .ok_or(ResourceAccessStoreError::Corrupt)?
                        .id,
                );
            }
        }
        ResourceOwner::Person { subject } => {
            ids.extend(
                select_personal(store, subject, query, page, session)
                    .await?
                    .into_iter()
                    .map(|agent| agent.id),
            );
        }
    }
    let mut rows = Vec::with_capacity(ids.len());
    for id in ids {
        rows.push(read_snapshot(store, &id, session).await?);
    }
    read_statuses(store, &mut rows, session).await?;
    Ok(rows)
}

fn unavailable() -> SandboxStoreError {
    SandboxStoreError::Unavailable("Agent provenance inventory is unavailable".into())
}

async fn read_snapshot(
    store: &MongoSandboxStore,
    id: &layer2_core::AgentId,
    session: &mut ClientSession,
) -> Result<AgentChannelUsageSnapshot, ReadError> {
    let snapshot = super::agent_channel_usage::read_inventory_snapshot(store, id, session)
        .await
        .map_err(|error| match error {
            super::agent_channel_usage::UsageError::Driver(error) => ReadError::Driver(error),
            super::agent_channel_usage::UsageError::Domain(error) => {
                ReadError::Domain(match error {
                    SandboxStoreError::NotFound => ResourceAccessStoreError::NotFound,
                    SandboxStoreError::Conflict => ResourceAccessStoreError::Conflict,
                    SandboxStoreError::Unavailable(_) => ResourceAccessStoreError::Unavailable,
                    _ => ResourceAccessStoreError::Corrupt,
                })
            }
        })?;
    Ok(snapshot)
}

async fn read_statuses(
    store: &MongoSandboxStore,
    rows: &mut [AgentChannelUsageSnapshot],
    session: &mut ClientSession,
) -> Result<(), ReadError> {
    let agents = rows
        .iter()
        .map(|row| {
            row.provenance
                .resource
                .lineage
                .agent
                .as_ref()
                .ok_or(ResourceAccessStoreError::Corrupt)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let statuses = super::agent_task_status::read_many(store, agents, session)
        .await
        .map_err(|_| ResourceAccessStoreError::Unavailable)?;
    for row in rows {
        let agent = row
            .provenance
            .resource
            .lineage
            .agent
            .as_ref()
            .ok_or(ResourceAccessStoreError::Corrupt)?;
        row.task_status = *statuses
            .get(&agent.id)
            .ok_or(ResourceAccessStoreError::Corrupt)?;
    }
    Ok(())
}

fn personal_selection(
    subject: &layer2_core::SubjectId,
    query: &AgentListQuery,
    page: &PageRequest,
) -> Result<Vec<mongodb::bson::Document>, ReadError> {
    let mut filter = doc! {"owner":subject.as_str()};
    if let Some(id) = &query.sandbox_id {
        filter.insert("sandbox_id", id.as_str());
    }
    if let Some(id) = &query.workspace_id {
        filter.insert("workspace_id", id.as_str());
    }
    if let Some(status) = query.status {
        filter.insert(
            "status",
            record_bson(&status).map_err(|_| ResourceAccessStoreError::Corrupt)?,
        );
    }
    if let Some(cursor) = &page.cursor {
        filter.insert("_id", doc! {"$gt":cursor});
    }
    Ok(vec![
        doc! {"$match":filter},
        doc! {"$lookup":{"from":RESOURCE_POLICIES,"localField":"sandbox_id","foreignField":"_id","as":"inventory_policy"}},
        doc! {"$match":{"$or":[{"inventory_policy":{"$size":0}}, {"inventory_policy":{"$elemMatch":{"owner_kind":"person","owner_subject":subject.as_str()}}}]}},
        doc! {"$sort":{"_id":1}},
        doc! {"$limit":i64::from(page.limit)+1},
        doc! {"$unset":"inventory_policy"},
    ])
}
