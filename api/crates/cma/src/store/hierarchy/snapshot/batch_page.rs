//! Read projected Sandbox hierarchy details for a bounded page in one snapshot.
use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

use layer2_core::ids::{SandboxId, SubjectId};
use layer2_core::sandbox::store::{Page, PageRequest, MAX_PAGE_SIZE};
use layer2_core::sandbox::{
    Sandbox, SandboxAgentLineage, SandboxDetailRecord, SandboxStatus, Workspace, Worktree,
};
use mongodb::bson::{Bson, Document};
use mongodb::error::ErrorKind;

use super::agent_projection::{AgentReader as _, Projected};
use super::*;
use crate::store::sandbox_mongo::RESOURCE_POLICIES;

// Leave more than the fixed envelope overhead under Mongo's per-document limit.
const ENVELOPE_SAFE_BYTES: i32 = 16 * 1024 * 1024 - 256;

pub(super) async fn read(
    store: &MongoSandboxStore,
    ids: &[SandboxId],
    session: &mut ClientSession,
) -> Result<Vec<Option<SandboxDetailRecord>>, Error> {
    let unique_ids: Vec<&str> = ids
        .iter()
        .map(SandboxId::as_str)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if let Some(records) = read_union(store, ids, &unique_ids, session).await? {
        return Ok(records);
    }
    read_separate(store, ids, &unique_ids, session).await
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

async fn read_union(
    store: &MongoSandboxStore,
    ids: &[SandboxId],
    unique_ids: &[&str],
    session: &mut ClientSession,
) -> Result<Option<Vec<Option<SandboxDetailRecord>>>, Error> {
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
            "coll": store.workspaces.name(),
            "pipeline": [parent_match.clone(), tag_stage("workspace")],
        } },
        doc! { "$unionWith": {
            "coll": store.worktrees.name(),
            "pipeline": [parent_match, tag_stage("worktree")],
        } },
        doc! { "$unionWith": {
            "coll": store.agents.name(),
            "pipeline": agent_pipeline,
        } },
    ];
    let mut cursor = collection(&store.sandboxes, true)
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

async fn read_separate(
    store: &MongoSandboxStore,
    ids: &[SandboxId],
    unique_ids: &[&str],
    session: &mut ClientSession,
) -> Result<Vec<Option<SandboxDetailRecord>>, Error> {
    let duration = Duration::from_secs(10);
    let mut sandboxes = HashMap::with_capacity(unique_ids.len());
    let sandbox_collection = collection(&store.sandboxes, true);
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
    let mut cursor = collection(&store.workspaces, true)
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
    let mut cursor = collection(&store.worktrees, true)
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
    let agent_collection = collection(&store.agents, true);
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

/// Select a bounded page of personal Sandboxes and their projected hierarchy
/// children in one snapshot aggregate. Returns `Ok(None)` only when a joined
/// row exceeds Mongo's 16 MiB BSON ceiling so the caller can fall back to the
/// unjoined root + `$unionWith` detail path.
pub(super) async fn list_owner_details_once(
    store: &MongoSandboxStore,
    owner: &SubjectId,
    status: Option<SandboxStatus>,
    exclude_retired: bool,
    page: &PageRequest,
    session: &mut ClientSession,
) -> Result<Option<Page<SandboxDetailRecord>>, Error> {
    if page.limit == 0 || page.limit > MAX_PAGE_SIZE {
        return Err(SandboxStoreError::InvalidPage.into());
    }
    let filter = crate::store::sandbox_quarantine::exclude(super::super::owner_filter(
        owner,
        status,
        exclude_retired,
        page.cursor.as_deref(),
    ));
    let mut agent_lookup = doc! {
        "from": store.agents.name(),
        "localField": "sandbox._id",
        "foreignField": "sandbox_id",
        "as": "agents",
    };
    if let Some(projection) = Projected::projection() {
        agent_lookup.insert("pipeline", vec![doc! { "$project": projection }]);
    }
    let pipeline = vec![
        doc! { "$match": filter },
        doc! { "$sort": { "_id": 1 } },
        doc! { "$lookup": {
            "from": RESOURCE_POLICIES,
            "localField": "_id",
            "foreignField": "_id",
            "as": "inventory_policy",
        } },
        doc! { "$match": { "inventory_policy.owner_kind": { "$ne": "organization" } } },
        doc! { "$limit": i64::from(page.limit) + 1 },
        doc! { "$project": { "_id": 0, "sandbox": "$$ROOT", "inventory_policy": "$inventory_policy" } },
        doc! { "$unset": "sandbox.inventory_policy" },
        doc! { "$lookup": {
            "from": store.workspaces.name(),
            "localField": "sandbox._id",
            "foreignField": "sandbox_id",
            "as": "workspaces",
        } },
        doc! { "$lookup": {
            "from": store.worktrees.name(),
            "localField": "sandbox._id",
            "foreignField": "sandbox_id",
            "as": "worktrees",
        } },
        doc! { "$lookup": agent_lookup },
    ];
    let cursor = collection(&store.sandboxes, true)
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
        let Some(Bson::Document(sandbox_doc)) = row.remove("sandbox") else {
            return Err(corrupt_row().into());
        };
        let sandbox = read_sandbox(&sandbox_doc)?;
        super::super::validate_inventory_policy(&row, &sandbox)?;
        let mut workspaces = decode_docs(&mut row, "workspaces", read_workspace)?;
        workspaces.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
        let mut worktrees = decode_docs(&mut row, "worktrees", read_worktree)?;
        worktrees.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
        let mut agents = decode_docs(&mut row, "agents", Projected::read)?;
        agents.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
        items.push(SandboxDetailRecord::Projected(SandboxHierarchyRecord {
            sandbox,
            workspaces,
            worktrees,
            agents,
        }));
    }
    let has_more = items.len() > usize::from(page.limit);
    if has_more {
        items.pop();
    }
    let next = has_more.then(|| {
        items
            .last()
            .expect("a bounded page has a last sandbox")
            .sandbox()
            .id
            .to_string()
    });
    Ok(Some(Page { items, next }))
}

fn decode_docs<T>(
    row: &mut Document,
    field: &str,
    parse: fn(&Document) -> Result<T, SandboxStoreError>,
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
