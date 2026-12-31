//! How the retirement of a Sandbox closes its Worktrees, its Workspaces and its Agents.

use layer2_core::sandbox::{store::SandboxStoreError, Agent, WorkspaceStatus};
use layer2_core::WorkspaceId;
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};

use super::retirement_child_writes::child_settlement;
use super::retirement_terminal_log::preempt_retired_row;
use super::runtime_loss::guard_error;
use crate::guarded::{planned_preemption, stored_fence, PlannedPreemption};
use crate::sandbox_transactions::retirement_writes::{
    RetirementWriteBatch, WriteCheck, WriteErrorClass,
};
use crate::sandbox_transactions::ApplyError;
use crate::workspaces::{read_workspace, workspace_replacement_fields};
use crate::CoreStore;

pub mod rules;
use rules::{retired_child, ChildColumns, RetiredChild};

/// The Sandbox that is retired, under the names that its children store.
#[derive(Clone, Copy)]
pub struct RetiredParent<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
}

/// The end that one retirement gives to the children of its Sandbox.
#[derive(Clone, Copy)]
pub struct ChildEnd<'a> {
    pub parent: RetiredParent<'a>,
    pub at: &'a str,
    pub lease: &'a Document,
}

type ClosedFields = fn(&Document, ChildEnd<'_>) -> Result<Document, ApplyError>;

impl CoreStore {
    /// Close every open Worktree, then every open Workspace. `read` are the rows that the caller has read already, in the same order. Returns the closed Workspaces.
    // formal: blocked — Close the Worktrees before the Workspaces and name only the Workspaces. | MongoDB driver | Each child is decided by close_children. | retirement_child_close::worktrees_close_before_their_workspaces
    pub async fn plan_retired_children(
        &self,
        session: &mut ClientSession,
        end: ChildEnd<'_>,
        read: Option<(Vec<Document>, Vec<Document>)>,
        batch: &mut RetirementWriteBatch,
    ) -> Result<Vec<WorkspaceId>, ApplyError> {
        let (worktrees, workspaces) = read.unzip();
        let (trees, spaces) = (self.worktree_rows(), self.workspace_rows());
        close_children(&trees, session, end, worktrees, closed_worktree, batch).await?;
        let closed =
            close_children(&spaces, session, end, workspaces, closed_workspace, batch).await?;
        Ok(closed.into_iter().map(WorkspaceId).collect())
    }
}

/// A row whose fence can be read joins the batch. Every other row is read again and closed at once.
// formal: blocked — Queue the takeover of each row, then write the rows without a readable fence. | MongoDB driver and BSON | The kit decides which fence can be read, and plans or refuses each takeover. A refused child ends the retirement. | retirement_child_close::a_row_without_a_readable_fence_is_closed_at_once
async fn close_children(
    rows: &Collection<Document>,
    session: &mut ClientSession,
    end: ChildEnd<'_>,
    read: Option<Vec<Document>>,
    closed_fields: ClosedFields,
    batch: &mut RetirementWriteBatch,
) -> Result<Vec<String>, ApplyError> {
    let children = match read {
        Some(children) => children,
        None => open_children(rows, session, end.parent.sandbox).await?,
    };
    let (mut closed, mut unread) = (Vec::new(), Vec::new());
    for child in children {
        let id = child.get_str("_id").map_err(unreadable)?.to_owned();
        let change = doc! { "$set": closed_fields(&child, end)? };
        match stored_fence(&child) {
            Ok(fence) => {
                let planned = planned_preemption(&id, fence, end.lease.clone(), change);
                push_planned(batch, rows, planned.map_err(guard_error)?);
            }
            Err(_) => unread.push((id.clone(), change)),
        }
        closed.push(id);
    }
    for (id, change) in unread {
        preempt_retired_row(rows, session, &id, end.lease, change).await?;
    }
    Ok(closed)
}

// formal: blocked — Read every child of the Sandbox that is not removed. | MongoDB driver | The caller's transaction reads one snapshot. A failed read keeps its driver error. | retirement_child_close::worktrees_close_before_their_workspaces
async fn open_children(
    rows: &Collection<Document>,
    session: &mut ClientSession,
    sandbox: &str,
) -> Result<Vec<Document>, ApplyError> {
    let open = doc! { "sandbox_id": sandbox, "status": { "$ne": "removed" } };
    let find = rows.find(open).session(&mut *session);
    let mut cursor = find.await.map_err(ApplyError::Driver)?;
    let mut children = Vec::new();
    while let Some(child) = cursor.next(&mut *session).await {
        children.push(child.map_err(ApplyError::Driver)?);
    }
    Ok(children)
}

/// Queue one takeover. The batch fails when the row has moved on.
// formal: blocked — Require one matched row for the planned update. | MongoDB driver models | The filter and the update stay as the kit planned them. | retirement_child_close::worktrees_close_before_their_workspaces
pub fn push_planned(
    batch: &mut RetirementWriteBatch,
    rows: &Collection<Document>,
    planned: PlannedPreemption,
) {
    batch.push_update_one(
        rows.namespace(),
        planned.filter,
        planned.update,
        false,
        WriteCheck::MatchedOne,
        WriteErrorClass::Default,
    );
}

/// The new status and the next revision of a child, in its columns and in its record.
// formal: core — Compare the columns with the record and the parent, then count one revision. | BSON | A row without a record is refused. BSON compares the values of both sides. | sandbox_storage::retirement_child_close::rules::retired_child
pub fn retired_child_fields(
    row: &Document,
    parent: RetiredParent<'_>,
    status: &str,
) -> Result<Document, ApplyError> {
    let record = row.get_document("record").map_err(unreadable)?;
    let columns = ChildColumns {
        owner: row.get_str("owner").ok(),
        record_owner: record.get_str("owner").ok(),
        sandbox: record.get_str("sandbox_id").ok(),
        id: (row.get("_id"), record.get("id")),
        status: (row.get("status"), record.get("status")),
        revision: (row.get("revision"), record.get("revision")),
    };
    let revision = row.get_i64("revision");
    let same = <Bson as PartialEq>::eq;
    match retired_child(columns, revision, parent.owner, parent.sandbox, same) {
        RetiredChild::Next(revision) => Ok(doc! {
            "status": status,
            "record.status": status,
            "revision": revision,
            "record.revision": revision,
        }),
        RetiredChild::Disagrees => Err(unreadable("retirement child lineage disagrees")),
        RetiredChild::Unreadable(error) => Err(unreadable(error)),
        RetiredChild::Overflow => Err(unreadable("retirement child revision overflow")),
    }
}

// formal: blocked — Close a Worktree by its status and its revision. | BSON | One forwarding call with the status of a removed row. | retirement_child_close::worktrees_close_before_their_workspaces
fn closed_worktree(row: &Document, end: ChildEnd<'_>) -> Result<Document, ApplyError> {
    retired_child_fields(row, end.parent, "removed")
}

// formal: blocked — Close the whole Workspace record under its next revision. | Layer 2 Workspace and BSON | The columns are checked before the record is decoded. The work of the Workspace has no lease and no failure left. | retirement_child_close::a_closed_workspace_keeps_no_work
fn closed_workspace(row: &Document, end: ChildEnd<'_>) -> Result<Document, ApplyError> {
    let columns = retired_child_fields(row, end.parent, "removed")?;
    let mut workspace = read_workspace(row).map_err(ApplyError::Domain)?;
    let revision = columns.get_i64("revision").map_err(unreadable)?;
    workspace.revision = u64::try_from(revision).map_err(unreadable)?;
    workspace.status = WorkspaceStatus::Removed;
    workspace.removed_at = Some(end.at.into());
    workspace.failed = None;
    workspace.work.reset_schedule(end.at.into());
    workspace_replacement_fields(&workspace).map_err(ApplyError::Domain)
}

/// Close an Agent and settle the operation of the lease in the same update.
// formal: blocked — Add the settled operation to the update that takes the next fence. | BSON | The kit plans the fence. The settlement names the same fence and the revision of the closed Agent. | retirement_child_close::an_agent_closes_with_its_settled_operation
pub fn planned_agent_end(
    agent: &Agent,
    fence: Option<i64>,
    lease: &Document,
    fields: Document,
) -> Result<PlannedPreemption, ApplyError> {
    let change = doc! { "$set": fields };
    let planned = planned_preemption(agent.id.as_str(), fence, lease.clone(), change);
    let mut planned = planned.map_err(guard_error)?;
    let settled = child_settlement(lease, planned.fence, agent.revision).map_err(unreadable)?;
    let settled = settled.update.get_document("$set").map_err(unreadable)?;
    let update = planned.update.get_document_mut("$set");
    update.map_err(unreadable)?.extend(settled.clone());
    Ok(planned)
}

// formal: blocked — Report a child that the retirement cannot use. | formatting | The text of the refusal stays as it is. | retirement_child_close::a_child_of_another_sandbox_is_refused
fn unreadable(detail: impl std::fmt::Display) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(detail.to_string()))
}
