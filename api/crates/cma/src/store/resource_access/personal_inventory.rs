//! One fresh snapshot fences every selected Agent before release.
use cma_access::store_inventory::{self, AgentInventoryKey};
use layer2_core::resource_access::{
    PersonalAgentOrphanFence, ResourceAccessSnapshot, ResourceAccessStoreError, ResourceTarget,
    MAX_ACTIVE_RESOURCE_SHARES,
};
use layer2_core::sandbox::store::{AgentProvenanceOmission, MAX_PAGE_SIZE};
use layer2_core::sandbox::Agent;
use mongodb::{
    bson::{doc, Document},
    Client, Collection,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use super::{snapshot_lineage::LineageCollections, ReadError};
use crate::store::sandbox_mongo::MongoSandboxStore;

mod decode;
pub(super) mod parents;
pub(in crate::store) mod provenance;
pub(super) mod sandbox_fence;

fn plan_for_store(store: &MongoSandboxStore, agents: &[Agent], captured: bool) -> Vec<Document> {
    plan_inventory(store.into(), store.resource_shares.name(), agents, captured)
}

fn plan_inventory(
    collections: LineageCollections<'_>,
    shares: &str,
    agents: &[Agent],
    captured: bool,
) -> Vec<Document> {
    let keys: Vec<_> = agents
        .iter()
        .map(|agent| AgentInventoryKey {
            id: agent.id.as_str(),
            sandbox_id: agent.sandbox_id.as_str(),
            workspace_id: agent.workspace_id.as_str(),
            worktree_id: agent.worktree_id.as_str(),
        })
        .collect();
    store_inventory::plan(&collections.names(), shares, &keys, captured)
}

impl MongoSandboxStore {
    pub(crate) fn with_resource_list_batch_reads(mut self, enabled: bool) -> Self {
        self.resource_list_batch_reads = enabled;
        self
    }
}

pub(super) async fn fence(
    store: &MongoSandboxStore,
    agents: &[Agent],
) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
    if agents.is_empty() {
        return Ok(Vec::new());
    }
    if agents.len() > usize::from(MAX_PAGE_SIZE) + 1
        || agents
            .windows(2)
            .any(|pair| pair[0].id.as_str() >= pair[1].id.as_str())
    {
        return Err(ResourceAccessStoreError::Invalid);
    }
    let rows = read(store, agents).await.map_err(error)?;
    if rows.len() != agents.len()
        || rows.iter().zip(agents).any(|(row, selected)| {
            row.lineage
                .agent
                .as_ref()
                .is_none_or(|agent| agent != selected)
        })
    {
        return Err(ResourceAccessStoreError::Conflict);
    }
    Ok(rows)
}

/// Resolve identifiers and read complete authority in one snapshot session.
/// The initial identifier lookup and the set-based ancestry/share read share
/// one snapshot session, so a missing or changed Agent cannot be released.
pub(super) async fn fence_targets(
    store: &MongoSandboxStore,
    targets: &[ResourceTarget],
) -> Result<Vec<ResourceAccessSnapshot>, ReadError> {
    let ids: Vec<_> = targets
        .iter()
        .map(|target| match target {
            ResourceTarget::Agent { agent_id } => Ok(agent_id.as_str()),
            _ => Err(ResourceAccessStoreError::Invalid),
        })
        .collect::<Result<_, _>>()?;
    if ids.is_empty() || ids.len() > usize::from(MAX_PAGE_SIZE) + 1 {
        return Err(ResourceAccessStoreError::Invalid.into());
    }
    let unique_ids: Vec<_> = ids
        .iter()
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut session = store.client.start_session().snapshot(true).await?;
    let collection = crate::store::snapshot_collection::collection(&store.agents, true);
    let mut cursor = collection
        .find(doc! {"_id":{"$in":&unique_ids}})
        .sort(doc! {"_id":1})
        .limit(unique_ids.len() as i64 + 1)
        .batch_size(unique_ids.len() as u32 + 2)
        .max_time(Duration::from_secs(3))
        .session(&mut session)
        .await?;
    let mut agents = Vec::with_capacity(unique_ids.len());
    while cursor.advance(&mut session).await? {
        let agent = crate::store::agent_reads::read_list_agent(cursor.current().as_bytes())
            .map_err(|_| ResourceAccessStoreError::Corrupt)?;
        agents.push(agent);
    }
    if agents.len() != unique_ids.len() {
        return Err(ResourceAccessStoreError::NotFound.into());
    }
    if agents
        .iter()
        .zip(&unique_ids)
        .any(|(agent, id)| agent.id.as_str() != *id)
    {
        return Err(ResourceAccessStoreError::Conflict.into());
    }
    let rows = read_captured_sources(store, &agents, &mut session, Vec::new(), |_, _| {
        Err(ResourceAccessStoreError::Corrupt)
    })
    .await?;
    if rows.len() != agents.len()
        || rows
            .iter()
            .zip(&agents)
            .any(|(row, agent)| row.lineage.agent.as_ref() != Some(agent))
    {
        return Err(ResourceAccessStoreError::Conflict.into());
    }
    let by_id: BTreeMap<_, _> = rows
        .into_iter()
        .map(|row| {
            let id = row
                .lineage
                .agent
                .as_ref()
                .expect("validated Agent fence")
                .id
                .to_string();
            (id, row)
        })
        .collect();
    ids.into_iter()
        .map(|id| {
            by_id
                .get(id)
                .cloned()
                .ok_or(ResourceAccessStoreError::Conflict)
        })
        .collect::<Result<Vec<_>, _>>()
        .map_err(Into::into)
}

async fn read(
    store: &MongoSandboxStore,
    agents: &[Agent],
) -> Result<Vec<ResourceAccessSnapshot>, ReadError> {
    let mut session = store.client.start_session().snapshot(true).await?;
    read_with_sources(store, agents, &mut session, Vec::new(), |_, _| {
        Err(ResourceAccessStoreError::Corrupt)
    })
    .await
}

pub(in crate::store) async fn orphan_fence(
    client: &Client,
    collections: LineageCollections<'_>,
    shares: &str,
    agents: &[Agent],
) -> Result<PersonalAgentOrphanFence, ResourceAccessStoreError> {
    if agents.len() > usize::from(MAX_PAGE_SIZE)
        || agents.windows(2).any(|pair| pair[0].id >= pair[1].id)
    {
        return Err(ResourceAccessStoreError::Invalid);
    }
    let mut session = client
        .start_session()
        .snapshot(true)
        .await
        .map_err(|_| ResourceAccessStoreError::Unavailable)?;
    let mut orphaned = Vec::new();
    let agents_collection = collections.agents;
    let pipeline = plan_inventory(collections, shares, agents, false);
    let complete = read_sources(
        agents_collection,
        agents,
        &mut session,
        false,
        pipeline,
        |_, _| Err(ResourceAccessStoreError::Corrupt),
        Some(&mut orphaned),
    )
    .await
    .map_err(error)?;
    Ok(PersonalAgentOrphanFence {
        complete,
        orphaned: orphaned.into_iter().map(|row| row.agent).collect(),
    })
}

pub(super) async fn confirm_agent_projection_orphan(
    store: &MongoSandboxStore,
    agent: &Agent,
) -> Result<bool, ResourceAccessStoreError> {
    async fn confirm(store: &MongoSandboxStore, agent: &Agent) -> Result<bool, ReadError> {
        let mut session = store.client.start_session().snapshot(true).await?;
        let current = crate::store::snapshot_collection::collection(&store.agents, true)
            .find_one(doc! {"_id":agent.id.as_str(), "owner":agent.owner.as_str()})
            .max_time(Duration::from_secs(3))
            .session(&mut session)
            .await?
            .ok_or(ResourceAccessStoreError::Conflict)?;
        let current = crate::store::agents::read_agent(&current)
            .map_err(|_| ResourceAccessStoreError::Corrupt)?;
        if &current != agent {
            return Err(ResourceAccessStoreError::Conflict.into());
        }
        let agents = std::slice::from_ref(&current);
        let mut orphaned = Vec::new();
        let complete = read_sources(
            &store.agents,
            agents,
            &mut session,
            true,
            plan_for_store(store, agents, true),
            |_, _| Err(ResourceAccessStoreError::Corrupt),
            Some(&mut orphaned),
        )
        .await?;
        Ok(complete.is_empty() && orphaned.len() == 1 && orphaned[0].agent == *agent)
    }
    confirm(store, agent).await.map_err(error)
}

#[tracing::instrument(
    level = "debug",
    target = "cma.agent_inventory",
    name = "fence_sources",
    skip_all
)]
pub(in crate::store) async fn read_with_sources(
    store: &MongoSandboxStore,
    agents: &[Agent],
    session: &mut mongodb::ClientSession,
    extra: Vec<Document>,
    consume: impl FnMut(&str, Document) -> Result<(), ResourceAccessStoreError>,
) -> Result<Vec<ResourceAccessSnapshot>, ReadError> {
    let mut pipeline = plan_for_store(store, agents, false);
    pipeline.extend(extra);
    read_sources(
        &store.agents,
        agents,
        session,
        false,
        pipeline,
        consume,
        None,
    )
    .await
}

/// Reuse only Agents decoded from a prior query in the supplied snapshot.
/// This is source reuse within one capture, never a fresh authorization fence.
#[tracing::instrument(
    level = "debug",
    target = "cma.agent_inventory",
    name = "capture_sources",
    skip_all
)]
pub(in crate::store) async fn read_captured_sources(
    store: &MongoSandboxStore,
    agents: &[Agent],
    session: &mut mongodb::ClientSession,
    extra: Vec<Document>,
    consume: impl FnMut(&str, Document) -> Result<(), ResourceAccessStoreError>,
) -> Result<Vec<ResourceAccessSnapshot>, ReadError> {
    capture_sources(store, agents, session, extra, consume, None).await
}

async fn capture_sources(
    store: &MongoSandboxStore,
    agents: &[Agent],
    session: &mut mongodb::ClientSession,
    extra: Vec<Document>,
    consume: impl FnMut(&str, Document) -> Result<(), ResourceAccessStoreError>,
    omitted: Option<&mut Vec<AgentProvenanceOmission>>,
) -> Result<Vec<ResourceAccessSnapshot>, ReadError> {
    let mut pipeline = plan_for_store(store, agents, true);
    pipeline.extend(extra);
    read_sources(
        &store.agents,
        agents,
        session,
        true,
        pipeline,
        consume,
        omitted,
    )
    .await
}

#[tracing::instrument(
    level = "debug",
    target = "cma.agent_inventory",
    name = "sources",
    skip_all
)]
async fn read_sources(
    agents_collection: &Collection<Document>,
    agents: &[Agent],
    session: &mut mongodb::ClientSession,
    captured: bool,
    pipeline: Vec<Document>,
    mut consume: impl FnMut(&str, Document) -> Result<(), ResourceAccessStoreError>,
    orphaned: Option<&mut Vec<AgentProvenanceOmission>>,
) -> Result<Vec<ResourceAccessSnapshot>, ReadError> {
    let max_rows = agents.len();
    let collection = crate::store::snapshot_collection::collection(agents_collection, true);
    let mut cursor = collection
        .aggregate(pipeline)
        // A full small-record page fits in the initial reply. Mongo still
        // enforces its byte ceiling; getMore is counted by the route tests.
        .batch_size((max_rows * (10 + 4 * (MAX_ACTIVE_RESOURCE_SHARES + 1)) + 1024) as u32)
        .max_time(Duration::from_secs(3))
        .comment(if captured {
            "cma.personal_agent_evidence"
        } else {
            "cma.personal_agent_inventory"
        })
        .session(&mut *session)
        .await?;
    let mut sources = if captured {
        decode::Sources::captured(agents)
    } else {
        decode::Sources::default()
    };
    let mut kind: Option<String> = None;
    let mut telemetry = crate::store::mongo_read_telemetry::Read::find(collection.name());
    while cursor.advance(session).await? {
        let document = cursor.current();
        telemetry.document(document.as_bytes().len());
        if let Some(source_kind) = kind.take() {
            sources.insert(&source_kind, document, max_rows, &mut consume)?;
        } else {
            let (source_kind, value) = decode::frame(document)?;
            match value {
                Some(source) => sources.insert(source_kind, source, max_rows, &mut consume)?,
                None => kind = Some(source_kind.to_owned()),
            }
        }
    }
    if kind.is_some() {
        return Err(ResourceAccessStoreError::Corrupt.into());
    }
    let result = sources.page(orphaned)?;
    telemetry.complete();
    Ok(result)
}

fn error(error: ReadError) -> ResourceAccessStoreError {
    match error {
        ReadError::Domain(error) => error,
        ReadError::Driver(_) => ResourceAccessStoreError::Unavailable,
    }
}
