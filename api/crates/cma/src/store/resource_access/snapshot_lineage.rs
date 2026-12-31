//! Fetch validated ancestry in one consistent snapshot without combining output rows.
use layer2_core::ids::AgentCommandId;
use layer2_core::resource_access::{
    ResourceAccessSnapshot, ResourceAccessStoreError, ResourceLineage, ResourcePolicyRecord,
    ResourceTarget, MAX_ACTIVE_RESOURCE_SHARES,
};
use layer2_core::sandbox::{store::SandboxStoreError, Sandbox};
use mongodb::bson::{doc, Bson, Document};
use mongodb::{ClientSession, Collection};

use super::super::{
    agents::read_agent, sandbox_mongo::MongoSandboxStore, sandboxes::read_sandbox,
    workspaces::read_workspace, worktrees::read_worktree,
};
use super::{records, ReadError};

pub(in crate::store) type SandboxReader = fn(&Document) -> Result<Sandbox, SandboxStoreError>;

const FIELDS: [&str; 6] = [
    "agent",
    "worktree",
    "workspace",
    "sandbox",
    "assigned",
    "policy",
];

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
        .batch_size(FIELDS.len() as u32 + 1)
        .session(&mut *session)
        .await?;
    let mut documents = Vec::with_capacity(FIELDS.len());
    while cursor.advance(&mut *session).await? {
        documents.push(cursor.deserialize_current()?);
        if documents.len() > FIELDS.len() {
            return Err(ResourceAccessStoreError::Corrupt.into());
        }
    }
    decode_initial(target, documents, observe_absence, read_parent).map_err(Into::into)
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
    let (collection, pipeline) = plan_with_shares(store, target, command);
    let collection = super::super::snapshot_collection::collection(collection, snapshot_session);
    let fixed = FIELDS.len() + usize::from(command.is_some());
    let max_docs = fixed + MAX_ACTIVE_RESOURCE_SHARES + 1;
    let mut cursor = collection
        .aggregate(pipeline)
        .batch_size((max_docs + 1) as u32)
        .session(&mut *session)
        .await?;
    let mut documents = Vec::with_capacity(FIELDS.len() + 2);
    while cursor.advance(&mut *session).await? {
        documents.push(cursor.deserialize_current()?);
        if documents.len() > max_docs {
            return Err(ResourceAccessStoreError::Capacity.into());
        }
    }
    if documents.is_empty() {
        return Err(ResourceAccessStoreError::NotFound.into());
    }
    if documents.len() < fixed {
        return Err(ResourceAccessStoreError::Corrupt.into());
    }
    let share_docs = documents.split_off(fixed);
    let record = command
        .and_then(|_| documents.pop())
        .filter(|row| !row.is_empty());
    let (lineage, policy) = decode_initial(target, documents, observe_absence, read_parent)?;
    let sandbox_id = &lineage.sandbox.id;
    let mut shares = Vec::with_capacity(share_docs.len());
    for document in share_docs {
        shares.push(records::read_share(sandbox_id, &document)?);
        if shares.len() > MAX_ACTIVE_RESOURCE_SHARES {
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
    decode_initial(target, documents, false, read_sandbox)
}

fn decode_initial(
    target: &ResourceTarget,
    documents: Vec<Document>,
    observe_absence: bool,
    read_parent: SandboxReader,
) -> Result<(ResourceLineage, Option<ResourcePolicyRecord>), ResourceAccessStoreError> {
    if documents.is_empty() {
        return Err(ResourceAccessStoreError::NotFound);
    }
    let [agent, worktree, workspace, sandbox, assigned, policy]: [Document; 6] = documents
        .try_into()
        .map_err(|_| ResourceAccessStoreError::Corrupt)?;
    // Keep the existing complete record readers, including their indexed-field
    // agreement checks. A join result alone never establishes valid lineage.
    let agent = matches!(target, ResourceTarget::Agent { .. })
        .then(|| read_agent(&agent))
        .transpose()
        .map_err(|_| ResourceAccessStoreError::Corrupt)?;
    let worktree = matches!(
        target,
        ResourceTarget::Agent { .. } | ResourceTarget::Worktree { .. }
    )
    .then(|| read_worktree(&worktree))
    .transpose()
    .map_err(|_| ResourceAccessStoreError::Corrupt)?;
    let workspace = (!matches!(target, ResourceTarget::Sandbox { .. }))
        .then(|| read_workspace(&workspace))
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
    let sandbox = read_parent(&sandbox).map_err(|_| ResourceAccessStoreError::Corrupt)?;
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
        let assigned = read_agent(&assigned).map_err(|_| ResourceAccessStoreError::Corrupt)?;
        lineage.validate_worktree_agent(&assigned)?;
    }
    let policy = (!policy.is_empty())
        .then(|| records::read_policy(&policy))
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
    store: LineageCollections<'a>,
    target: &ResourceTarget,
) -> (&'a Collection<Document>, Vec<Document>) {
    let (collection, mut pipeline) = plan_joins(store, target);
    // Intermediate aggregation documents may exceed the BSON output limit.
    // Emit each unchanged source record separately, so legal retained ancestry
    // is not required to fit into a single combined 16 MiB result document.
    let documents: Vec<Document> = FIELDS
        .iter()
        .map(|field| doc! {"$ifNull":[format!("${field}"), {}]})
        .collect();
    pipeline.extend([
        doc! {"$project":{"_id":0,"records":documents}},
        doc! {"$unwind":"$records"},
        doc! {"$replaceWith":"$records"},
    ]);
    (collection, pipeline)
}

fn plan_with_shares<'a>(
    store: &'a MongoSandboxStore,
    target: &ResourceTarget,
    command: Option<&AgentCommandId>,
) -> (&'a Collection<Document>, Vec<Document>) {
    let (collection, mut pipeline) = plan_joins(store.into(), target);
    let share_limit = MAX_ACTIVE_RESOURCE_SHARES as i64 + 1;
    let shares_lookup = match target {
        ResourceTarget::Sandbox { sandbox_id } => doc! { "$lookup": {
            "from": store.resource_shares.name(),
            "pipeline": [
                { "$match": {
                    "sandbox_id": sandbox_id.as_str(),
                    "revoked": false,
                    "selector_kind": "sandbox",
                    "selector_id": sandbox_id.as_str(),
                } },
                { "$sort": { "_id": 1 } },
                { "$limit": share_limit },
            ],
            "as": "shares",
        } },
        ResourceTarget::Agent { .. }
        | ResourceTarget::Workspace { .. }
        | ResourceTarget::Worktree { .. } => {
            let sandbox = doc! {
                "selector_kind": "sandbox",
                "$expr": scalar_or_array_eq("$selector_id", "$$sbx_id"),
            };
            let selector = if let ResourceTarget::Agent { agent_id } = target {
                doc! { "$or": [sandbox, { "selector_kind": "agent", "selector_id": agent_id.as_str() }] }
            } else {
                sandbox
            };
            // Guard the joined parent. Filtering the foreign field with $ne:null
            // would hide malformed [null, id] shares from the record decoder.
            doc! { "$lookup": {
                "from": store.resource_shares.name(),
                "localField": "sandbox._id",
                "foreignField": "sandbox_id",
                "let": { "sbx_id": "$sandbox._id" },
                "pipeline": [
                    { "$match": { "revoked": false, "$expr": { "$eq": [{ "$type": "$$sbx_id" }, "string"] } } },
                    { "$match": selector },
                    { "$sort": { "_id": 1 } },
                    { "$limit": share_limit },
                ],
                "as": "shares",
            } }
        }
    };
    pipeline.push(shares_lookup);
    let mut documents: Vec<Document> = FIELDS
        .iter()
        .map(|field| doc! {"$ifNull":[format!("${field}"), {}]})
        .collect();
    if let Some(command) = command {
        // Keep the receipt in its own row: every original record may already
        // approach the BSON size limit. A miss cannot shift the share rows.
        pipeline.push(doc! {"$lookup": {
            "from": store.agent_commands.name(),
            "pipeline": [{"$match":{"_id":command.as_str()}}],
            "as":"receipt",
        }});
        documents.push(doc! {"$ifNull": [{"$first": "$receipt"}, {}]});
    }
    pipeline.extend([
        doc! {"$project":{"_id":0,"records":{"$concatArrays":[documents, {"$ifNull":["$shares", []]}]}}},
        doc! {"$unwind":"$records"},
        doc! {"$replaceWith":"$records"},
    ]);
    (collection, pipeline)
}

fn scalar_or_array_eq(field: &str, expected: &str) -> Document {
    doc! { "$cond": [
        { "$isArray": field },
        { "$in": [expected, field] },
        { "$eq": [field, expected] },
    ] }
}

fn plan_joins<'a>(
    store: LineageCollections<'a>,
    target: &ResourceTarget,
) -> (&'a Collection<Document>, Vec<Document>) {
    let (collection, id, root) = match target {
        ResourceTarget::Agent { agent_id } => (store.agents, agent_id.as_str(), "agent"),
        ResourceTarget::Worktree { worktree_id } => {
            (store.worktrees, worktree_id.as_str(), "worktree")
        }
        ResourceTarget::Workspace { workspace_id } => {
            (store.workspaces, workspace_id.as_str(), "workspace")
        }
        ResourceTarget::Sandbox { sandbox_id } => (store.sandboxes, sandbox_id.as_str(), "sandbox"),
    };
    let mut wrapped = Document::new();
    wrapped.insert(root, "$$ROOT");
    let mut pipeline = vec![doc! {"$match":{"_id":id}}];
    if matches!(target, ResourceTarget::Sandbox { .. }) {
        pipeline.push(sandbox_sidecar_projection());
    } else if matches!(target, ResourceTarget::Agent { .. }) {
        pipeline.push(agent_sidecar_projection());
    }
    pipeline.push(doc! {"$replaceWith":wrapped});
    if matches!(target, ResourceTarget::Agent { .. }) {
        join(
            &mut pipeline,
            store.worktrees,
            "agent.record.worktree_id",
            "worktree",
        );
    }
    if matches!(
        target,
        ResourceTarget::Agent { .. } | ResourceTarget::Worktree { .. }
    ) {
        join(
            &mut pipeline,
            store.workspaces,
            "worktree.record.workspace_id",
            "workspace",
        );
    }
    if !matches!(target, ResourceTarget::Sandbox { .. }) {
        join_sandbox(
            &mut pipeline,
            store.sandboxes,
            "workspace.record.sandbox_id",
        );
    }
    if matches!(target, ResourceTarget::Worktree { .. }) {
        join_agent(
            &mut pipeline,
            store.agents,
            "worktree.record.agent_id",
            "assigned",
        );
    }
    join(
        &mut pipeline,
        store.resource_policies,
        "sandbox._id",
        "policy",
    );
    (collection, pipeline)
}

/// Drop unused top-level operational sidecars from Agent documents without
/// altering `record` or any field read by `read_agent`.
fn agent_sidecar_projection() -> Document {
    doc! { "$set": {
        "agent_log_integrity_v1": "$$REMOVE",
        "agent_message_checkpoint": "$$REMOVE",
        "agent_message_checkpoint_lease": "$$REMOVE",
        "worker_failure_pacing_v1": "$$REMOVE",
        "op_terminal_result": "$$REMOVE",
        "op_quiescence_target": "$$REMOVE",
        "op_committed_phase": "$$REMOVE",
    } }
}

/// Drop unused top-level operational sidecars from Sandbox documents without
/// altering `record` or any field read by `read_sandbox`, `settled_rollback`,
/// `legacy_finalization`, `sandbox_inventory`, or desktop/profile callers.
fn sandbox_sidecar_projection() -> Document {
    let keep_rollback_receipt = doc! { "$and": [
        { "$ne": [{ "$ifNull": ["$record.lifecycle.runtime_update.request.failure", Bson::Null] }, Bson::Null] },
        { "$eq": [{ "$ifNull": ["$record.lifecycle.runtime_update.request.failed_at", Bson::Null] }, Bson::Null] },
        { "$eq": [{ "$ifNull": ["$record.lifecycle.runtime_update.request.completed_at", Bson::Null] }, Bson::Null] },
        { "$eq": [{ "$ifNull": ["$record.lifecycle.runtime_update.request.cancelled_at", Bson::Null] }, Bson::Null] },
    ] };
    let rollback_field = |path: &str| {
        doc! { "$cond": [keep_rollback_receipt.clone(), path, "$$REMOVE"] }
    };
    doc! { "$set": {
        "warm_pool_v2_claim_guard": "$$REMOVE",
        "op_terminal_result": rollback_field("$op_terminal_result"),
        "op_image_update_result": rollback_field("$op_image_update_result"),
        "op_image_update_target": rollback_field("$op_image_update_target"),
        "op_image_update_rollback": "$$REMOVE",
        "op_image_update_target_dispatch": "$$REMOVE",
        "op_committed_phase": rollback_field("$op_committed_phase"),
        "op_quiescence_target": "$$REMOVE",
        "op_rollback_proof": "$$REMOVE",
        "op_rollback_cause": "$$REMOVE",
        "op_rollback_receiver_incarnation": "$$REMOVE",
    } }
}

fn join_agent(
    pipeline: &mut Vec<Document>,
    collection: &Collection<Document>,
    local: &str,
    field: &str,
) {
    pipeline.push(doc! {"$lookup":{
        "from":collection.name(), "localField":local, "foreignField":"_id",
        // Valid references are scalar IDs; malformed arrays must not fan out.
        "pipeline":[{"$limit":1}, agent_sidecar_projection()], "as":field,
    }});
    let mut flatten = Document::new();
    flatten.insert(
        field,
        doc! {"$ifNull":[{"$arrayElemAt":[format!("${field}"),0]},{}]},
    );
    pipeline.push(doc! {"$set":flatten});
}

fn join_sandbox(pipeline: &mut Vec<Document>, collection: &Collection<Document>, local: &str) {
    pipeline.push(doc! {"$lookup":{
        "from":collection.name(), "localField":local, "foreignField":"_id",
        // Valid references are scalar IDs; malformed arrays must not fan out.
        "pipeline":[{"$limit":1}, sandbox_sidecar_projection()], "as":"sandbox",
    }});
    pipeline.push(doc! {"$set":{"sandbox":{"$ifNull":[{"$arrayElemAt":["$sandbox",0]},{}]}}});
}

fn join(pipeline: &mut Vec<Document>, collection: &Collection<Document>, local: &str, field: &str) {
    pipeline.push(doc! {"$lookup":{
        "from":collection.name(), "localField":local, "foreignField":"_id",
        // Valid references are scalar IDs; malformed arrays must not fan out.
        "pipeline":[{"$limit":1}], "as":field,
    }});
    let mut flatten = Document::new();
    flatten.insert(
        field,
        doc! {"$ifNull":[{"$arrayElemAt":[format!("${field}"),0]},{}]},
    );
    pipeline.push(doc! {"$set":flatten});
}
