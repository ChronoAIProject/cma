//! Read projected Sandbox hierarchy details for a bounded page in one snapshot.
use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

use layer2_core::ids::SandboxId;
use layer2_core::sandbox::store::{Page, PageRequest, MAX_PAGE_SIZE};
use layer2_core::sandbox::{
    Sandbox, SandboxAgentLineage, SandboxDetailRecord, SandboxSummaryLineageRecord,
    SandboxWorkspaceLineage, SandboxWorktreeLineage, Workspace, Worktree,
};
use mongodb::error::ErrorKind;
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};

use layer2_core::sandbox::{store::SandboxStoreError, SandboxHierarchyRecord};

use crate::{
    rules::retained_text,
    sandbox_storage::require_version,
    sandbox_summary_projection,
    snapshot_agent_projection::{rules::projection_revision_matches, AgentReader as _, Projected},
    snapshot_batched_children::rules::ChildEnvelope,
    worktrees::read_worktree,
};

pub mod rules;
use rules::{
    children_are_read, inventory_has_next, inventory_window, joined_value, page_envelope,
    page_slot, union_batch_size, uses_bson_size_fallback, JoinedField, PageEnvelope,
};

pub struct BatchPageCollections<'a> {
    pub sandboxes: &'a Collection<Document>,
    pub workspaces: &'a Collection<Document>,
    pub worktrees: &'a Collection<Document>,
    pub agents: &'a Collection<Document>,
}

type ReadSandbox = fn(&Document) -> Result<Sandbox, SandboxStoreError>;
type ReadWorkspace = fn(&Document) -> Result<Workspace, SandboxStoreError>;

pub struct SummaryReaders {
    pub read_summary: fn(&mut Document) -> Result<Sandbox, SandboxStoreError>,
    pub validate_policy: fn(&Document, &Sandbox) -> Result<(), SandboxStoreError>,
    pub require_workspace_schema: fn(&Document) -> Result<(), String>,
}

// Leave more than the fixed envelope overhead under Mongo's per-document limit.
const ENVELOPE_SAFE_BYTES: i32 = 16 * 1024 * 1024 - 256;

// formal: core — Read the requested Sandbox page in one caller snapshot. | MongoDB cursor and legacy aggregate decoders | Preserve the sole oversized-child compatibility result and its same-session fallback. Also decided by snapshot_batch_page::rules::union_batch_size. | snapshot_batch_page::rules::page_envelope
pub async fn read<E>(
    collections: &BatchPageCollections<'_>,
    ids: &[SandboxId],
    session: &mut ClientSession,
    read_sandbox: ReadSandbox,
    read_workspace: ReadWorkspace,
) -> Result<Vec<Option<SandboxDetailRecord>>, E>
where
    E: From<mongodb::error::Error> + From<SandboxStoreError>,
{
    let unique_ids: Vec<&str> = ids
        .iter()
        .map(SandboxId::as_str)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if let Some(records) = read_union::<E>(
        collections,
        ids,
        &unique_ids,
        session,
        read_sandbox,
        read_workspace,
    )
    .await?
    {
        return Ok(records);
    }
    read_separate::<E>(
        collections,
        ids,
        &unique_ids,
        session,
        read_sandbox,
        read_workspace,
    )
    .await
}

// formal: no decision — Render the original literal envelope and size threshold.
fn tag_stage(kind: &str) -> Document {
    doc! {
        "$replaceWith": {
            "$cond": [
                { "$gt": [{ "$bsonSize": "$$ROOT" }, ENVELOPE_SAFE_BYTES] },
                { "kind": { "$literal": "oversized" } },
                { "kind": { "$literal": kind }, "value": "$$ROOT" },
            ]
        }
    }
}

// formal: core — Classify and decode the joined page at the existing bounds. | BSON envelopes and MongoDB session | Keep child parent-membership and exact decoder errors, and the sole oversized envelope fallback. Also decided by snapshot_batch_page::rules::union_batch_size. | snapshot_batch_page::rules::page_envelope
async fn read_union<E>(
    collections: &BatchPageCollections<'_>,
    ids: &[SandboxId],
    unique_ids: &[&str],
    session: &mut ClientSession,
    read_sandbox: ReadSandbox,
    read_workspace: ReadWorkspace,
) -> Result<Option<Vec<Option<SandboxDetailRecord>>>, E>
where
    E: From<mongodb::error::Error> + From<SandboxStoreError>,
{
    let duration = Duration::from_secs(10);
    let parent_match = doc! { "$match": { "sandbox_id": { "$in": unique_ids } } };
    let mut agent_pipeline = vec![parent_match.clone()];
    if let Some(projection) = Projected::projection() {
        agent_pipeline.push(doc! { "$project": projection });
    }
    agent_pipeline.push(tag_stage("agent"));
    let pipeline = vec![
        doc! { "$match": { "_id": { "$in": unique_ids } } },
        tag_stage("sandbox"),
        doc! { "$unionWith": {
            "coll": collections.workspaces.name(),
            "pipeline": [parent_match.clone(), tag_stage("workspace")],
        } },
        doc! { "$unionWith": {
            "coll": collections.worktrees.name(),
            "pipeline": [parent_match, tag_stage("worktree")],
        } },
        doc! { "$unionWith": {
            "coll": collections.agents.name(),
            "pipeline": agent_pipeline,
        } },
    ];
    let mut cursor = collections
        .sandboxes
        .aggregate(pipeline)
        .batch_size(union_batch_size(unique_ids.len()).ok_or(SandboxStoreError::InvalidPage)?)
        .max_time(duration)
        .session(&mut *session)
        .await?;
    let mut sandboxes = HashMap::with_capacity(unique_ids.len());
    let mut raw_workspaces = Vec::new();
    let mut raw_worktrees = Vec::new();
    let mut raw_agents = Vec::new();
    while cursor.advance(&mut *session).await? {
        let mut row = cursor.deserialize_current()?;
        let kind = page_envelope(row.get_str("kind").map_err(|_| corrupt_row())?);
        if kind == PageEnvelope::Child(ChildEnvelope::Oversized) {
            return Ok(None);
        }
        let Some(Bson::Document(value)) = row.remove("value") else {
            return Err(corrupt_row().into());
        };
        match kind {
            PageEnvelope::Sandbox => {
                let sandbox = read_sandbox(&value)?;
                sandboxes.insert(sandbox.id.clone(), sandbox);
            }
            PageEnvelope::Child(ChildEnvelope::Workspace) => raw_workspaces.push(value),
            PageEnvelope::Child(ChildEnvelope::Worktree) => raw_worktrees.push(value),
            PageEnvelope::Child(ChildEnvelope::Agent) => raw_agents.push(value),
            _ => return Err(corrupt_row().into()),
        }
    }
    if sandboxes.is_empty() {
        return Ok(Some(vec![None; ids.len()]));
    }
    let mut workspaces: HashMap<SandboxId, Vec<Workspace>> = HashMap::new();
    for doc in raw_workspaces {
        if !doc
            .get_str("sandbox_id")
            .ok()
            .is_some_and(|id| sandboxes.contains_key(&SandboxId(id.to_owned())))
        {
            continue;
        }
        let workspace = read_workspace(&doc)?;
        workspaces
            .entry(workspace.sandbox_id.clone())
            .or_default()
            .push(workspace);
    }
    let mut worktrees: HashMap<SandboxId, Vec<Worktree>> = HashMap::new();
    for doc in raw_worktrees {
        if !doc
            .get_str("sandbox_id")
            .ok()
            .is_some_and(|id| sandboxes.contains_key(&SandboxId(id.to_owned())))
        {
            continue;
        }
        let worktree = read_worktree(&doc)?;
        worktrees
            .entry(worktree.sandbox_id.clone())
            .or_default()
            .push(worktree);
    }
    let mut agents: HashMap<SandboxId, Vec<SandboxAgentLineage>> = HashMap::new();
    for doc in raw_agents {
        if !doc
            .get_str("sandbox_id")
            .ok()
            .is_some_and(|id| sandboxes.contains_key(&SandboxId(id.to_owned())))
        {
            continue;
        }
        let agent = Projected::read(&doc)?;
        agents
            .entry(agent.sandbox_id.clone())
            .or_default()
            .push(agent);
    }
    Ok(Some(assemble_results(
        ids, sandboxes, workspaces, worktrees, agents,
    )))
}

// formal: core — Read the parents, then their Workspaces, Worktrees and Agents on the caller session. | MongoDB cursors | Without a parent send no further query and assemble the empty maps in the same way. | snapshot_batch_page::rules::children_are_read
async fn read_separate<E>(
    collections: &BatchPageCollections<'_>,
    ids: &[SandboxId],
    unique_ids: &[&str],
    session: &mut ClientSession,
    read_sandbox: ReadSandbox,
    read_workspace: ReadWorkspace,
) -> Result<Vec<Option<SandboxDetailRecord>>, E>
where
    E: From<mongodb::error::Error> + From<SandboxStoreError>,
{
    let duration = Duration::from_secs(10);
    let mut sandboxes = HashMap::with_capacity(unique_ids.len());
    let sandbox_collection = collections.sandboxes;
    let mut cursor = sandbox_collection
        .find(doc! { "_id": { "$in": unique_ids } })
        .max_time(duration)
        .session(&mut *session)
        .await?;
    while cursor.advance(&mut *session).await? {
        let sandbox = read_sandbox(&cursor.deserialize_current()?)?;
        sandboxes.insert(sandbox.id.clone(), sandbox);
    }
    if !children_are_read(sandboxes.len()) {
        return Ok(assemble_results(
            ids,
            sandboxes,
            HashMap::new(),
            HashMap::new(),
            HashMap::new(),
        ));
    }
    let present_ids: Vec<&str> = sandboxes.keys().map(SandboxId::as_str).collect();
    let parent_filter = doc! { "sandbox_id": { "$in": &present_ids } };

    let mut workspaces: HashMap<SandboxId, Vec<Workspace>> = HashMap::new();
    let mut cursor = collections
        .workspaces
        .find(parent_filter.clone())
        .max_time(duration)
        .session(&mut *session)
        .await?;
    while cursor.advance(&mut *session).await? {
        let workspace = read_workspace(&cursor.deserialize_current()?)?;
        workspaces
            .entry(workspace.sandbox_id.clone())
            .or_default()
            .push(workspace);
    }

    let mut worktrees: HashMap<SandboxId, Vec<Worktree>> = HashMap::new();
    let mut cursor = collections
        .worktrees
        .find(parent_filter.clone())
        .max_time(duration)
        .session(&mut *session)
        .await?;
    while cursor.advance(&mut *session).await? {
        let worktree = read_worktree(&cursor.deserialize_current()?)?;
        worktrees
            .entry(worktree.sandbox_id.clone())
            .or_default()
            .push(worktree);
    }

    let mut agents: HashMap<SandboxId, Vec<SandboxAgentLineage>> = HashMap::new();
    let agent_collection = collections.agents;
    let mut find = agent_collection.find(parent_filter).max_time(duration);
    if let Some(projection) = Projected::projection() {
        find = find.projection(projection);
    }
    let mut cursor = find.session(&mut *session).await?;
    while cursor.advance(&mut *session).await? {
        let agent = Projected::read(&cursor.deserialize_current()?)?;
        agents
            .entry(agent.sandbox_id.clone())
            .or_default()
            .push(agent);
    }
    Ok(assemble_results(
        ids, sandboxes, workspaces, worktrees, agents,
    ))
}

// formal: core — Give each requested ID its own result, in request order. | HashMap lookup and slice sort | Sort the children of each collection by their ID. | snapshot_batch_page::rules::page_slot
fn assemble_results(
    ids: &[SandboxId],
    sandboxes: HashMap<SandboxId, Sandbox>,
    workspaces: HashMap<SandboxId, Vec<Workspace>>,
    worktrees: HashMap<SandboxId, Vec<Worktree>>,
    agents: HashMap<SandboxId, Vec<SandboxAgentLineage>>,
) -> Vec<Option<SandboxDetailRecord>> {
    let mut results = Vec::with_capacity(ids.len());
    for id in ids {
        let slot = page_slot(
            sandboxes.get(id),
            workspaces.get(id).map(Vec::as_slice),
            worktrees.get(id).map(Vec::as_slice),
            agents.get(id).map(Vec::as_slice),
        );
        let Some(slot) = slot else {
            results.push(None);
            continue;
        };
        let mut row_workspaces = Vec::from(slot.workspaces);
        row_workspaces.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
        let mut row_worktrees = Vec::from(slot.worktrees);
        row_worktrees.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
        let mut row_agents = Vec::from(slot.agents);
        row_agents.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
        results.push(Some(SandboxDetailRecord::Projected(
            SandboxHierarchyRecord {
                credential_renewal_requires_approval: false,
                credential_renewal_agent_id: None,
                sandbox: slot.sandbox.clone(),
                workspaces: row_workspaces,
                worktrees: row_worktrees,
                agents: row_agents,
            },
        )));
    }
    results
}

/// Select a bounded page of personal Sandboxes and minimal child lineage
/// projections in one snapshot aggregate. Returns `Ok(None)` only when a joined
/// row exceeds Mongo's 16 MiB BSON ceiling so the caller can fall back to the
/// unjoined root + `$unionWith` detail path.
// formal: core — Resolve bounded owner summary pages with the original continuation. | MongoDB cursor, BSON and policy decoder | Strictly preserve errors and the selected command-size fallback. Also decided by snapshot_batch_page::rules::inventory_has_next, snapshot_batch_page::rules::uses_bson_size_fallback. | snapshot_batch_page::rules::inventory_window
pub async fn list_owner_details_once<E>(
    collections: &BatchPageCollections<'_>,
    page: &PageRequest,
    session: &mut ClientSession,
    owner_filter: impl FnOnce() -> Document,
    resource_policies: &str,
    readers: SummaryReaders,
) -> Result<Option<Page<SandboxSummaryLineageRecord>>, E>
where
    E: From<mongodb::error::Error> + From<SandboxStoreError>,
{
    let window =
        inventory_window(page.limit, MAX_PAGE_SIZE).ok_or(SandboxStoreError::InvalidPage)?;
    let filter = owner_filter();
    let mut agent_lookup = doc! {
        "from": collections.agents.name(),
        "localField": "_id",
        "foreignField": "sandbox_id",
        "as": "inventory_agents",
    };
    if let Some(projection) = Projected::projection() {
        agent_lookup.insert("pipeline", vec![doc! { "$project": projection }]);
    }
    let pipeline = vec![
        doc! { "$match": filter },
        doc! { "$sort": { "_id": 1 } },
        doc! { "$lookup": {
            "from": resource_policies,
            "localField": "_id",
            "foreignField": "_id",
            "pipeline": [doc! { "$project": sandbox_summary_projection::inventory_policy_projection() }],
            "as": "inventory_policy",
        } },
        doc! { "$match": { "inventory_policy.owner_kind": { "$ne": "organization" } } },
        doc! { "$limit": window.query_limit },
        sandbox_summary_projection::root_projection_stage(),
        doc! { "$lookup": {
            "from": collections.workspaces.name(),
            "localField": "_id",
            "foreignField": "sandbox_id",
            "pipeline": [doc! { "$project": workspace_lineage_projection() }],
            "as": "inventory_workspaces",
        } },
        doc! { "$lookup": {
            "from": collections.worktrees.name(),
            "localField": "_id",
            "foreignField": "sandbox_id",
            "pipeline": [doc! { "$project": worktree_lineage_projection() }],
            "as": "inventory_worktrees",
        } },
        doc! { "$lookup": agent_lookup },
    ];
    let cursor = collections
        .sandboxes
        .aggregate(pipeline)
        .batch_size(window.cursor_batch)
        .max_time(Duration::from_secs(10))
        .session(&mut *session)
        .await;
    let mut cursor = match cursor {
        Ok(cursor) => cursor,
        Err(error) if is_bson_size_limit(&error) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let mut items = Vec::new();
    loop {
        match cursor.advance(&mut *session).await {
            Ok(true) => {}
            Ok(false) => break,
            Err(error) if is_bson_size_limit(&error) => return Ok(None),
            Err(error) => return Err(error.into()),
        }
        let mut row = cursor.deserialize_current()?;
        let sandbox = (readers.read_summary)(&mut row)?;
        (readers.validate_policy)(&row, &sandbox)?;
        let workspaces = decode_docs(&mut row, "inventory_workspaces", |document| {
            read_workspace_lineage(document, readers.require_workspace_schema)
        })?;
        let worktrees = decode_docs(&mut row, "inventory_worktrees", read_worktree_lineage)?;
        let agents = decode_docs(&mut row, "inventory_agents", Projected::read)?;
        items.push(SandboxSummaryLineageRecord {
            sandbox,
            workspaces,
            worktrees,
            agents,
        });
    }
    let has_more = inventory_has_next(items.len(), page.limit);
    if has_more {
        items.pop();
    }
    let next = has_more.then(|| {
        items
            .last()
            .expect("a bounded page has a last sandbox")
            .sandbox
            .id
            .to_string()
    });
    Ok(Some(Page { items, next }))
}

// formal: no decision — Return the literal Workspace lineage projection.
fn workspace_lineage_projection() -> Document {
    doc! {
        "_id": 1, "document_schema_version": 1,
        "sandbox_id": 1, "owner": 1, "revision": 1,
        "record.id": 1, "record.sandbox_id": 1, "record.owner": 1, "record.revision": 1,
    }
}

// formal: no decision — Return the literal Worktree lineage projection.
fn worktree_lineage_projection() -> Document {
    doc! {
        "_id": 1, "document_schema_version": 1,
        "workspace_id": 1, "sandbox_id": 1, "owner": 1, "revision": 1,
        "record.id": 1, "record.workspace_id": 1, "record.sandbox_id": 1,
        "record.owner": 1, "record.revision": 1, "record.agent_id": 1,
    }
}

// formal: core — Match the indexed Workspace identity to the decoded lineage. | BSON and Work Schema | Check exact strings and signed revision. Also decided by snapshot_agent_projection::rules::projection_revision_matches. | rules::retained_text
fn read_workspace_lineage(
    document: &Document,
    require_workspace_schema: fn(&Document) -> Result<(), String>,
) -> Result<SandboxWorkspaceLineage, SandboxStoreError> {
    require_workspace_schema(document).map_err(SandboxStoreError::Corrupt)?;
    let record = document.get_document("record").map_err(|_| corrupt_row())?;
    let workspace: SandboxWorkspaceLineage =
        mongodb::bson::deserialize_from_document(record.clone()).map_err(|_| corrupt_row())?;
    if retained_text(document.get_str("_id").ok(), workspace.id.as_str()).is_err()
        || retained_text(
            document.get_str("sandbox_id").ok(),
            workspace.sandbox_id.as_str(),
        )
        .is_err()
        || retained_text(document.get_str("owner").ok(), workspace.owner.as_str()).is_err()
        || !projection_revision_matches(workspace.revision, document.get_i64("revision").ok())
    {
        return Err(corrupt_row());
    }
    Ok(workspace)
}

// formal: core — Match the indexed Worktree lineage to the decoded record. | BSON and version reader | Check exact strings and signed revision. Also decided by snapshot_agent_projection::rules::projection_revision_matches. | rules::retained_text
fn read_worktree_lineage(document: &Document) -> Result<SandboxWorktreeLineage, SandboxStoreError> {
    require_version(document).map_err(SandboxStoreError::Corrupt)?;
    let record = document.get_document("record").map_err(|_| corrupt_row())?;
    let worktree: SandboxWorktreeLineage =
        mongodb::bson::deserialize_from_document(record.clone()).map_err(|_| corrupt_row())?;
    if retained_text(document.get_str("_id").ok(), worktree.id.as_str()).is_err()
        || retained_text(
            document.get_str("workspace_id").ok(),
            worktree.workspace_id.as_str(),
        )
        .is_err()
        || retained_text(
            document.get_str("sandbox_id").ok(),
            worktree.sandbox_id.as_str(),
        )
        .is_err()
        || retained_text(document.get_str("owner").ok(), worktree.owner.as_str()).is_err()
        || !projection_revision_matches(worktree.revision, document.get_i64("revision").ok())
    {
        return Err(corrupt_row());
    }
    Ok(worktree)
}

// formal: core — Decode every document of one joined list, stopping at the first refusal. | BSON values | The caller supplies the decoder. | snapshot_batch_page::rules::joined_value
fn decode_docs<T>(
    row: &mut Document,
    field: &str,
    parse: impl Fn(&Document) -> Result<T, SandboxStoreError>,
) -> Result<Vec<T>, SandboxStoreError> {
    let list = match row.remove(field) {
        Some(Bson::Array(entries)) => JoinedField::Found(entries),
        Some(_) => JoinedField::OtherType,
        None => JoinedField::Missing,
    };
    let entries = joined_value(list).ok_or_else(corrupt_row)?;
    let mut rows = Vec::with_capacity(entries.len());
    for entry in entries {
        let document = match entry {
            Bson::Document(document) => JoinedField::Found(document),
            _ => JoinedField::OtherType,
        };
        let document = joined_value(document).ok_or_else(corrupt_row)?;
        rows.push(parse(&document)?);
    }
    Ok(rows)
}

// formal: core — Fall back only on the existing MongoDB command codes. | MongoDB driver error | Pass the code from a command reply to the original case table. | snapshot_batch_page::rules::uses_bson_size_fallback
fn is_bson_size_limit(error: &mongodb::error::Error) -> bool {
    let command_code = match error.kind.as_ref() {
        ErrorKind::Command(command) => Some(command.code),
        _ => None,
    };
    uses_bson_size_fallback(command_code)
}

// formal: no decision — Render the existing batched row corruption.
fn corrupt_row() -> SandboxStoreError {
    SandboxStoreError::Corrupt("invalid batched Sandbox hierarchy row".into())
}
