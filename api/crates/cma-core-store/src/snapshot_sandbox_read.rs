//! Read a Sandbox and its children on the caller's original snapshot.
use layer2_core::{
    sandbox::{store::SandboxStoreError, Sandbox, SandboxHierarchyRecord, Workspace},
    SandboxId,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use crate::{
    snapshot_agent_projection::AgentReader, snapshot_batched_children, worktrees::read_worktree,
};

pub mod rules;
use rules::snapshot_uses_batch;

pub struct SnapshotCollections<'a> {
    pub sandboxes: &'a Collection<Document>,
    pub workspaces: &'a Collection<Document>,
    pub worktrees: &'a Collection<Document>,
    pub agents: &'a Collection<Document>,
    pub snapshot: bool,
    pub batched: bool,
}

// formal: core — Read the original hierarchy on one session and use the same-session fallback for a large tagged child. | MongoDB reads and BSON decoders | Use the unchanged root, batch and individual child read order. Also decided by snapshot_batched_children::rules::child_envelope. | snapshot_sandbox_read::rules::snapshot_uses_batch
pub async fn read<R: AgentReader, E>(
    collections: SnapshotCollections<'_>,
    id: &SandboxId,
    session: &mut ClientSession,
    read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    read_workspace: fn(&Document) -> Result<Workspace, SandboxStoreError>,
) -> Result<Option<SandboxHierarchyRecord<R::Record>>, E>
where
    E: From<mongodb::error::Error> + From<SandboxStoreError>,
{
    let Some(document) = collections
        .sandboxes
        .find_one(doc! {"_id":id.as_str()})
        .max_time(std::time::Duration::from_secs(10))
        .session(&mut *session)
        .await?
    else {
        return Ok(None);
    };
    let sandbox = read_sandbox(&document)?;
    if snapshot_uses_batch(collections.snapshot, collections.batched) {
        if let Some(children) = snapshot_batched_children::read::<R, E>(
            collections.workspaces,
            collections.worktrees.name(),
            collections.agents.name(),
            id,
            session,
            read_workspace,
        )
        .await?
        {
            return Ok(Some(SandboxHierarchyRecord {
                sandbox,
                workspaces: children.workspaces,
                worktrees: children.worktrees,
                agents: children.agents,
            }));
        }
        // A selected row too large for its envelope needs compatibility reads.
        // Keep the same session so the fallback cannot mix snapshot times.
    }
    let workspaces = read_children::<_, E>(
        collections.workspaces,
        doc! {"sandbox_id":id.as_str()},
        None,
        session,
        read_workspace,
    )
    .await?;
    let worktrees = read_children::<_, E>(
        collections.worktrees,
        doc! {"sandbox_id":id.as_str()},
        None,
        session,
        read_worktree,
    )
    .await?;
    let agents = read_children::<_, E>(
        collections.agents,
        doc! {"sandbox_id":id.as_str()},
        R::projection(),
        session,
        R::read,
    )
    .await?;
    Ok(Some(SandboxHierarchyRecord {
        sandbox,
        workspaces,
        worktrees,
        agents,
    }))
}

// formal: no decision — Stream the optional caller projection and original sorted MongoDB rows through the caller decoder.
pub async fn read_children<T, E>(
    collection: &Collection<Document>,
    filter: Document,
    projection: Option<Document>,
    session: &mut ClientSession,
    parse: fn(&Document) -> Result<T, SandboxStoreError>,
) -> Result<Vec<T>, E>
where
    E: From<mongodb::error::Error> + From<SandboxStoreError>,
{
    let mut find = collection
        .find(filter)
        .sort(doc! {"_id":1})
        .max_time(std::time::Duration::from_secs(10));
    if let Some(projection) = projection {
        find = find.projection(projection);
    }
    let mut cursor = find.session(&mut *session).await?;
    let mut values = Vec::new();
    while cursor.advance(&mut *session).await? {
        values.push(parse(&cursor.deserialize_current()?)?);
    }
    Ok(values)
}
