//! Fetch validated ancestry in one consistent snapshot without combining output rows.
use cma_access::store_snapshot::{
    self, ParentInventoryRows, SnapshotAncestry, SnapshotAncestryError, SnapshotCollections,
    SnapshotRoot, SnapshotRowLayout, ANCESTRY_ROWS,
};
use layer2_core::ids::AgentCommandId;
use layer2_core::resource_access::{
    ResourceAccessSnapshot, ResourceAccessStoreError, ResourceLineage, ResourcePolicyRecord,
    ResourceTarget,
};
use layer2_core::sandbox::{store::SandboxStoreError, Sandbox};
use mongodb::bson::Document;
use mongodb::{ClientSession, Collection};

use super::super::{
    agents::read_agent, sandbox_mongo::MongoSandboxStore, sandboxes::read_sandbox,
    workspaces::read_workspace, worktrees::read_worktree,
};
use super::{records, ReadError};

pub(in crate::store) type SandboxReader = fn(&Document) -> Result<Sandbox, SandboxStoreError>;

pub(in crate::store) struct LineageCollections<'a> {
    pub agents: &'a Collection<Document>,
    pub worktrees: &'a Collection<Document>,
    pub workspaces: &'a Collection<Document>,
    pub sandboxes: &'a Collection<Document>,
    pub resource_policies: &'a Collection<Document>,
}

impl<'a> From<&'a MongoSandboxStore> for LineageCollections<'a> {
    fn from(store: &'a MongoSandboxStore) -> Self {
        Self {
            agents: &store.agents,
            worktrees: &store.worktrees,
            workspaces: &store.workspaces,
            sandboxes: &store.sandboxes,
            resource_policies: &store.resource_policies,
        }
    }
}

pub(in crate::store) async fn read_from(
    collections: LineageCollections<'_>,
    target: &ResourceTarget,
    session: &mut ClientSession,
    snapshot_session: bool,
) -> Result<(ResourceLineage, Option<ResourcePolicyRecord>), ReadError> {
    read_initial(
        collections,
        target,
        session,
        snapshot_session,
        false,
        read_sandbox,
    )
    .await
}

pub(super) async fn read_initial(
    collections: LineageCollections<'_>,
    target: &ResourceTarget,
    session: &mut ClientSession,
    snapshot_session: bool,
    observe_absence: bool,
    read_parent: SandboxReader,
) -> Result<(ResourceLineage, Option<ResourcePolicyRecord>), ReadError> {
    let (collection, pipeline) = plan_from(collections, target);
    let collection = super::super::snapshot_collection::collection(collection, snapshot_session);
    let mut cursor = collection
        .aggregate(pipeline)
        .batch_size(ANCESTRY_ROWS as u32 + 1)
        .session(&mut *session)
        .await?;
    let mut documents = Vec::with_capacity(ANCESTRY_ROWS);
    while cursor.advance(&mut *session).await? {
        documents.push(cursor.deserialize_current()?);
        if !store_snapshot::parent_inventory_rows_allowed(
            ParentInventoryRows::Ancestry,
            documents.len(),
        ) {
            return Err(ResourceAccessStoreError::Corrupt.into());
        }
    }
    decode_initial(target, &documents, observe_absence, read_parent).map_err(Into::into)
}

/// Fetch ancestry, policy, and active selector shares in one consistent
/// aggregation round-trip while emitting each source document separately.
pub(super) async fn read_initial_with_shares(
    store: &MongoSandboxStore,
    target: &ResourceTarget,
    session: &mut ClientSession,
    snapshot_session: bool,
    observe_absence: bool,
    read_parent: SandboxReader,
    command: Option<&AgentCommandId>,
) -> Result<(ResourceAccessSnapshot, Option<Document>), ReadError> {
    let collections = LineageCollections::from(store);
    let (root, pipeline) = store_snapshot::plan_with_shares(
        &collections.names(),
        target,
        store.resource_shares.name(),
        command.map(|id| (store.agent_commands.name(), id)),
    );
    let collection = collections.root(root);
    let collection = super::super::snapshot_collection::collection(collection, snapshot_session);
    let (_, max_docs) = store_snapshot::snapshot_row_bounds(command.is_some());
    let mut cursor = collection
        .aggregate(pipeline)
        .batch_size((max_docs + 1) as u32)
        .session(&mut *session)
        .await?;
    let mut documents = Vec::with_capacity(ANCESTRY_ROWS + 2);
    while cursor.advance(&mut *session).await? {
        documents.push(cursor.deserialize_current()?);
        if !store_snapshot::snapshot_query_rows_allowed(command.is_some(), documents.len()) {
            return Err(ResourceAccessStoreError::Capacity.into());
        }
    }
    let (receipt_index, share_start) =
        match store_snapshot::snapshot_row_layout(command, documents.len()) {
            SnapshotRowLayout::NotFound => return Err(ResourceAccessStoreError::NotFound.into()),
            SnapshotRowLayout::Corrupt => return Err(ResourceAccessStoreError::Corrupt.into()),
            SnapshotRowLayout::Rows {
                receipt_index,
                share_start,
            } => (receipt_index, share_start),
        };
    let share_docs = documents.split_off(share_start);
    let record = receipt_index
        .map(|index| documents.remove(index))
        .filter(|row| !row.is_empty());
    let (lineage, policy) = decode_initial(target, &documents, observe_absence, read_parent)?;
    let sandbox_id = &lineage.sandbox.id;
    let mut shares = Vec::with_capacity(share_docs.len());
    for document in share_docs {
        shares.push(records::read_share(sandbox_id, &document)?);
        if !store_snapshot::active_shares_allowed(shares.len()) {
            return Err(ResourceAccessStoreError::Capacity.into());
        }
    }
    let snapshot = ResourceAccessSnapshot {
        lineage,
        policy,
        shares,
    };
    snapshot.scope(target)?;
    Ok((snapshot, record))
}

pub(super) fn decode(
    target: &ResourceTarget,
    documents: Vec<Document>,
) -> Result<(ResourceLineage, Option<ResourcePolicyRecord>), ResourceAccessStoreError> {
    decode_initial(target, &documents, false, read_sandbox)
}

fn decode_initial(
    target: &ResourceTarget,
    documents: &[Document],
    observe_absence: bool,
    read_parent: SandboxReader,
) -> Result<(ResourceLineage, Option<ResourcePolicyRecord>), ResourceAccessStoreError> {
    let SnapshotAncestry {
        agent,
        worktree,
        workspace,
        sandbox,
        assigned,
        policy,
    } = store_snapshot::snapshot_ancestry(target, documents).map_err(|error| match error {
        SnapshotAncestryError::NotFound => ResourceAccessStoreError::NotFound,
        SnapshotAncestryError::Corrupt => ResourceAccessStoreError::Corrupt,
    })?;
    // Keep the existing complete record readers, including their indexed-field
    // agreement checks. A join result alone never establishes valid lineage.
    let agent = agent
        .map(read_agent)
        .transpose()
        .map_err(|_| ResourceAccessStoreError::Corrupt)?;
    let worktree = worktree
        .map(read_worktree)
        .transpose()
        .map_err(|_| ResourceAccessStoreError::Corrupt)?;
    let workspace = workspace
        .map(read_workspace)
        .transpose()
        .map_err(|_| ResourceAccessStoreError::Corrupt)?;
    if observe_absence && sandbox.is_empty() {
        if let (ResourceTarget::Agent { agent_id }, Some(agent), Some(workspace), Some(tree)) = (
            target,
            agent.as_ref(),
            workspace.as_ref(),
            worktree.as_ref(),
        ) {
            if agent.id != *agent_id {
                return Err(ResourceAccessStoreError::Corrupt);
            }
            ResourceLineage::validate_agent_parent_records(agent, workspace, tree)?;
            return Err(ResourceAccessStoreError::AgentSandboxAbsent(Box::new(
                agent.clone(),
            )));
        }
    }
    let sandbox = read_parent(sandbox).map_err(|_| ResourceAccessStoreError::Corrupt)?;
    let lineage = ResourceLineage {
        sandbox,
        workspace,
        worktree,
        agent,
    };
    lineage.validate(target)?;
    if matches!(target, ResourceTarget::Worktree { .. })
        && lineage
            .worktree
            .as_ref()
            .is_some_and(|tree| tree.agent_id.is_some())
    {
        let assigned = read_agent(assigned).map_err(|_| ResourceAccessStoreError::Corrupt)?;
        lineage.validate_worktree_agent(&assigned)?;
    }
    let policy = (!policy.is_empty())
        .then(|| records::read_policy(policy))
        .transpose()?;
    Ok((lineage, policy))
}

pub(super) fn plan<'a>(
    store: &'a MongoSandboxStore,
    target: &ResourceTarget,
) -> (&'a Collection<Document>, Vec<Document>) {
    plan_from(store.into(), target)
}

fn plan_from<'a>(
    collections: LineageCollections<'a>,
    target: &ResourceTarget,
) -> (&'a Collection<Document>, Vec<Document>) {
    let (root, pipeline) = store_snapshot::plan(&collections.names(), target);
    (collections.root(root), pipeline)
}

impl<'a> LineageCollections<'a> {
    pub(in crate::store) fn names(&self) -> SnapshotCollections<'_> {
        SnapshotCollections {
            agents: self.agents.name(),
            worktrees: self.worktrees.name(),
            workspaces: self.workspaces.name(),
            sandboxes: self.sandboxes.name(),
            resource_policies: self.resource_policies.name(),
        }
    }

    fn root(&self, root: SnapshotRoot) -> &'a Collection<Document> {
        match root {
            SnapshotRoot::Agent => self.agents,
            SnapshotRoot::Worktree => self.worktrees,
            SnapshotRoot::Workspace => self.workspaces,
            SnapshotRoot::Sandbox => self.sandboxes,
        }
    }
}
