use cma_access::store_discovery::{self, DiscoveryKind, DiscoveryScope as Scope, DiscoverySource};
use std::{collections::BTreeMap, time::Duration};

use layer2_core::resource_access::{
    ResourceAccessSnapshot, ResourceAccessStoreError, ResourceTarget,
};
use layer2_core::sandbox::store::PageRequest;
use layer2_core::sandbox::{Agent, AgentListQuery};
use layer2_core::{AgentId, SubjectId};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::super::{
    agent_reads::read_list_agent,
    sandbox_mongo::{record_bson, MongoSandboxStore, AGENTS},
    snapshot_collection,
};
use super::{personal_inventory, snapshot, ReadError};

pub(in crate::store) async fn read(
    store: &MongoSandboxStore,
    organization: &SubjectId,
    query: &AgentListQuery,
    page: &PageRequest,
    session: &mut ClientSession,
) -> Result<Vec<ResourceAccessSnapshot>, ReadError> {
    read_scope(
        store,
        Scope::Organization(organization),
        query,
        page,
        session,
        false,
    )
    .await
}

/// Only callers using explicit snapshot sessions may select union source reads.
pub(super) async fn read_batch(
    store: &MongoSandboxStore,
    organization: &SubjectId,
    query: &AgentListQuery,
    page: &PageRequest,
    session: &mut ClientSession,
) -> Result<Vec<ResourceAccessSnapshot>, ReadError> {
    read_scope(
        store,
        Scope::Organization(organization),
        query,
        page,
        session,
        true,
    )
    .await
}

pub(in crate::store) async fn read_shared(
    store: &MongoSandboxStore,
    recipient: &SubjectId,
    organizations: &[SubjectId],
    query: &AgentListQuery,
    page: &PageRequest,
    session: &mut ClientSession,
) -> Result<Vec<ResourceAccessSnapshot>, ReadError> {
    read_scope(
        store,
        Scope::Shared {
            recipient,
            organizations,
        },
        query,
        page,
        session,
        false,
    )
    .await
}

#[tracing::instrument(
    level = "debug",
    target = "cma.agent_inventory",
    name = "discovery",
    skip_all
)]
async fn read_scope(
    store: &MongoSandboxStore,
    scope: Scope<'_>,
    query: &AgentListQuery,
    page: &PageRequest,
    session: &mut ClientSession,
    batched: bool,
) -> Result<Vec<ResourceAccessSnapshot>, ReadError> {
    PageRequest::new(page.limit, page.cursor.clone())
        .map_err(|_| ResourceAccessStoreError::Invalid)?;
    let filter = agent_filter(query, page)?;
    let limit = store_discovery::discovery_lookahead(page.limit);
    let mut candidates = BTreeMap::<String, Agent>::new();
    // Each indexed ownership or grant branch still reads independently in
    // this snapshot and returns a bounded, deduplicated prefix.
    for (source, pipeline) in
        store_discovery::plan(DiscoveryKind::Agent, &scope, AGENTS, &filter, page.limit)
    {
        let collection = match source {
            DiscoverySource::Owner => &store.resource_policies,
            DiscoverySource::SandboxShare | DiscoverySource::AgentShare => &store.resource_shares,
        };
        let collection = if batched {
            snapshot_collection::collection(collection, true)
        } else {
            collection.clone()
        };
        let mut cursor = collection
            .aggregate(pipeline)
            .batch_size(u32::from(page.limit) + 2)
            .max_time(Duration::from_secs(10))
            .session(&mut *session)
            .await?;
        while cursor.advance(&mut *session).await? {
            let agent = read_list_agent(cursor.current().as_bytes())
                .map_err(|_| ResourceAccessStoreError::Corrupt)?;
            match candidates.entry(agent.id.to_string()) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(agent);
                }
                std::collections::btree_map::Entry::Occupied(entry) if entry.get() != &agent => {
                    return Err(ResourceAccessStoreError::Corrupt.into());
                }
                _ => {}
            }
        }
    }
    let selected: Vec<_> = candidates.into_values().take(limit as usize).collect();
    let mut batch = if batched {
        let values = personal_inventory::read_captured_sources(
            store,
            &selected,
            session,
            Vec::new(),
            |_, _| Err(ResourceAccessStoreError::Corrupt),
        )
        .await?;
        if values.len() != selected.len() {
            return Err(ResourceAccessStoreError::Corrupt.into());
        }
        Some(values.into_iter())
    } else {
        None
    };
    let mut items = Vec::with_capacity(selected.len());
    for candidate in selected {
        let value = match &mut batch {
            Some(values) => values.next().ok_or(ResourceAccessStoreError::Corrupt)?,
            None => {
                snapshot::read(
                    store,
                    &ResourceTarget::Agent {
                        agent_id: AgentId(candidate.id.to_string()),
                    },
                    session,
                )
                .await?
            }
        };
        let agent = match &scope {
            Scope::Organization(organization) => value.organization_agent(organization)?,
            Scope::Shared {
                recipient,
                organizations,
            } => value.shared_agent(recipient, organizations)?,
        };
        if agent != &candidate {
            return Err(ResourceAccessStoreError::Corrupt.into());
        }
        items.push(value);
    }
    Ok(items)
}

fn agent_filter(
    query: &AgentListQuery,
    page: &PageRequest,
) -> Result<Document, ResourceAccessStoreError> {
    let mut filter = Document::new();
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
    Ok(filter)
}
