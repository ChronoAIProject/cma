//! Stream individually validated children, never one joined hierarchy BSON row.
use layer2_core::sandbox::{store::SandboxStoreError, Workspace, Worktree};
use layer2_core::SandboxId;
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use crate::{snapshot_agent_projection::AgentReader, worktrees::read_worktree};

// Leave more than the fixed envelope overhead under Mongo's per-document limit.
const ENVELOPE_SAFE_BYTES: i32 = 16 * 1024 * 1024 - 128;

pub mod rules;
use rules::{agent_projection_index, child_envelope, ChildEnvelope};

pub struct Children<A> {
    pub workspaces: Vec<Workspace>,
    pub worktrees: Vec<Worktree>,
    pub agents: Vec<A>,
}

// formal: no decision — Render the literal child match and BSON-size envelope.
fn branch(id: &SandboxId, kind: &str) -> Vec<Document> {
    vec![
        doc! {"$match": {"sandbox_id": id.as_str()}},
        doc! {"$replaceWith": {"$cond": [
            {"$gt": [{"$bsonSize": "$$ROOT"}, ENVELOPE_SAFE_BYTES]},
            {"kind": {"$literal": "oversized"}},
            {"kind": {"$literal": kind}, "value": "$$ROOT"},
        ]}},
    ]
}

/// None requests the same-snapshot compatibility read for a near-limit record.
/// No driver or decoder failure is converted into a fallback or partial result.
// formal: core — Decode the original tagged snapshot child stream or use the large-row fallback. | MongoDB cursor and caller session | Retain decoder/driver errors and restore the original per-collection order. Also decided by snapshot_batched_children::rules::agent_projection_index. | snapshot_batched_children::rules::child_envelope
pub async fn read<R: AgentReader, E>(
    workspaces: &Collection<Document>,
    worktrees_name: &str,
    agents_name: &str,
    id: &SandboxId,
    session: &mut ClientSession,
    read_workspace: fn(&Document) -> Result<Workspace, SandboxStoreError>,
) -> Result<Option<Children<R::Record>>, E>
where
    E: From<mongodb::error::Error> + From<SandboxStoreError>,
{
    let pipeline = children_pipeline(id, worktrees_name, agents_name, R::projection());
    let mut cursor = workspaces
        .aggregate(pipeline)
        .max_time(std::time::Duration::from_secs(10))
        .session(&mut *session)
        .await?;
    let mut children = Children {
        workspaces: Vec::new(),
        worktrees: Vec::new(),
        agents: Vec::new(),
    };
    while cursor.advance(&mut *session).await? {
        let row = cursor.deserialize_current()?;
        let kind = child_envelope(row.get_str("kind").map_err(|_| invalid_row())?);
        if kind == ChildEnvelope::Oversized {
            return Ok(None);
        }
        let value = row.get_document("value").map_err(|_| invalid_row())?;
        match kind {
            ChildEnvelope::Workspace => children.workspaces.push(read_workspace(value)?),
            ChildEnvelope::Worktree => children.worktrees.push(read_worktree(value)?),
            ChildEnvelope::Agent => children.agents.push(R::read(value)?),
            ChildEnvelope::Unknown | ChildEnvelope::Oversized => return Err(invalid_row().into()),
        }
    }
    // $unionWith does not promise output ordering. Preserve the original
    // per-collection _id order without a blocking server sort or joined array.
    children
        .workspaces
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    children
        .worktrees
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    children.agents.sort_by(|a, b| R::id(a).cmp(R::id(b)));
    Ok(Some(children))
}

// formal: no decision — Keep the existing tagged row corruption.
fn invalid_row() -> SandboxStoreError {
    SandboxStoreError::Corrupt("invalid tagged hierarchy row".into())
}

// formal: core — Project Agent lineage before measuring the envelope size. | BSON aggregation pipeline | Keep the original Workspace, Worktree and Agent branches and place the optional projection in its proved slot. | snapshot_batched_children::rules::agent_projection_index
pub fn children_pipeline(
    id: &SandboxId,
    worktrees_name: &str,
    agents_name: &str,
    agent_projection: Option<Document>,
) -> Vec<Document> {
    let mut pipeline = branch(id, "workspace");
    pipeline
        .push(doc! {"$unionWith": {"coll": worktrees_name, "pipeline": branch(id, "worktree")}});
    let mut agents = branch(id, "agent");
    if let Some(projection) = agent_projection {
        // Project before the envelope-size check: the large unused payload must
        // neither cross the wire nor force a full-Agent fallback.
        agents.insert(agent_projection_index(), doc! {"$project": projection});
    }
    pipeline.push(doc! {"$unionWith": {"coll": agents_name, "pipeline": agents}});
    pipeline
}
