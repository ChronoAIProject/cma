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
    sandbox_storage::{i64_field_matches, require_version, signed, string_field_matches},
    sandbox_summary_projection,
    snapshot_agent_projection::{AgentReader as _, Projected},
    worktrees::read_worktree,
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
        .batch_size((unique_ids.len() * 16 + 64) as u32)
        .max_time(duration)
        .session(&mut *session)
        .await?;
    let mut sandboxes = HashMap::with_capacity(unique_ids.len());
    let mut raw_workspaces = Vec::new();
    let mut raw_worktrees = Vec::new();
    let mut raw_agents = Vec::new();
    while cursor.advance(&mut *session).await? {
        let mut row = cursor.deserialize_current()?;
        let kind = row.get_str("kind").map_err(|_| corrupt_row())?.to_owned();
        if kind == "oversized" {
            return Ok(None);
        }
        let Some(Bson::Document(value)) = row.remove("value") else {
            return Err(corrupt_row().into());
        };
        match kind.as_str() {
            "sandbox" => {
                let sandbox = read_sandbox(&value)?;
                sandboxes.insert(sandbox.id.clone(), sandbox);
            }
            "workspace" => raw_workspaces.push(value),
            "worktree" => raw_worktrees.push(value),
            "agent" => raw_agents.push(value),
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
    if sandboxes.is_empty() {
        return Ok(vec![None; ids.len()]);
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

fn assemble_results(
    ids: &[SandboxId],
    sandboxes: HashMap<SandboxId, Sandbox>,
    workspaces: HashMap<SandboxId, Vec<Workspace>>,
    worktrees: HashMap<SandboxId, Vec<Worktree>>,
    agents: HashMap<SandboxId, Vec<SandboxAgentLineage>>,
) -> Vec<Option<SandboxDetailRecord>> {
    let mut results = Vec::with_capacity(ids.len());
    for id in ids {
        let Some(sandbox) = sandboxes.get(id).cloned() else {
            results.push(None);
            continue;
        };
        let mut row_workspaces = workspaces.get(id).cloned().unwrap_or_default();
        row_workspaces.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
        let mut row_worktrees = worktrees.get(id).cloned().unwrap_or_default();
        row_worktrees.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
        let mut row_agents = agents.get(id).cloned().unwrap_or_default();
        row_agents.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
        results.push(Some(SandboxDetailRecord::Projected(
            SandboxHierarchyRecord {
                sandbox,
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
    if page.limit == 0 || page.limit > MAX_PAGE_SIZE {
        return Err(SandboxStoreError::InvalidPage.into());
    }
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
        doc! { "$limit": i64::from(page.limit) + 1 },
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
        .batch_size(u32::from(page.limit) + 2)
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
    let has_more = items.len() > usize::from(page.limit);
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

fn workspace_lineage_projection() -> Document {
    doc! {
        "_id": 1, "document_schema_version": 1,
        "sandbox_id": 1, "owner": 1, "revision": 1,
        "record.id": 1, "record.sandbox_id": 1, "record.owner": 1, "record.revision": 1,
    }
}

fn worktree_lineage_projection() -> Document {
    doc! {
        "_id": 1, "document_schema_version": 1,
        "workspace_id": 1, "sandbox_id": 1, "owner": 1, "revision": 1,
        "record.id": 1, "record.workspace_id": 1, "record.sandbox_id": 1,
        "record.owner": 1, "record.revision": 1, "record.agent_id": 1,
    }
}

fn read_workspace_lineage(
    document: &Document,
    require_workspace_schema: fn(&Document) -> Result<(), String>,
) -> Result<SandboxWorkspaceLineage, SandboxStoreError> {
    require_workspace_schema(document).map_err(SandboxStoreError::Corrupt)?;
    let record = document.get_document("record").map_err(|_| corrupt_row())?;
    let workspace: SandboxWorkspaceLineage =
        mongodb::bson::deserialize_from_document(record.clone()).map_err(|_| corrupt_row())?;
    let revision = signed(workspace.revision, "workspace revision").map_err(|_| corrupt_row())?;
    if !string_field_matches(document, "_id", workspace.id.as_str())
        || !string_field_matches(document, "sandbox_id", workspace.sandbox_id.as_str())
        || !string_field_matches(document, "owner", workspace.owner.as_str())
        || !i64_field_matches(document, "revision", revision)
    {
        return Err(corrupt_row());
    }
    Ok(workspace)
}

fn read_worktree_lineage(document: &Document) -> Result<SandboxWorktreeLineage, SandboxStoreError> {
    require_version(document).map_err(SandboxStoreError::Corrupt)?;
    let record = document.get_document("record").map_err(|_| corrupt_row())?;
    let worktree: SandboxWorktreeLineage =
        mongodb::bson::deserialize_from_document(record.clone()).map_err(|_| corrupt_row())?;
    let revision = signed(worktree.revision, "worktree revision").map_err(|_| corrupt_row())?;
    if !string_field_matches(document, "_id", worktree.id.as_str())
        || !string_field_matches(document, "workspace_id", worktree.workspace_id.as_str())
        || !string_field_matches(document, "sandbox_id", worktree.sandbox_id.as_str())
        || !string_field_matches(document, "owner", worktree.owner.as_str())
        || !i64_field_matches(document, "revision", revision)
    {
        return Err(corrupt_row());
    }
    Ok(worktree)
}

fn decode_docs<T>(
    row: &mut Document,
    field: &str,
    parse: impl Fn(&Document) -> Result<T, SandboxStoreError>,
) -> Result<Vec<T>, SandboxStoreError> {
    let Some(Bson::Array(entries)) = row.remove(field) else {
        return Err(corrupt_row());
    };
    entries
        .into_iter()
        .map(|entry| match entry {
            Bson::Document(doc) => parse(&doc),
            _ => Err(corrupt_row()),
        })
        .collect()
}

fn is_bson_size_limit(error: &mongodb::error::Error) -> bool {
    matches!(
        error.kind.as_ref(),
        ErrorKind::Command(command) if matches!(command.code, 4568 | 10334 | 17419)
    )
}

fn corrupt_row() -> SandboxStoreError {
    SandboxStoreError::Corrupt("invalid batched Sandbox hierarchy row".into())
}
