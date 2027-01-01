//! Read an Agent and its parents on one session, for one control.
use layer2_core::sandbox::{
    store::{AgentControlStoreError, AgentControlTarget, SandboxStoreError},
    Agent, Sandbox, Workspace, Worktree,
};
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    ClientSession, Collection,
};

use super::{check_parents, check_target, corrupt};
use crate::{
    agent_control_errors::store_error, agent_control_receipt::StoredControlReceipts,
    agent_restart_predecessor::read_control_receipts, workspaces::read_workspace,
    worktrees::read_worktree, CoreStore,
};

/// Why the lineage of a control could not be read or held.
#[derive(Debug)]
pub enum LineageError {
    Domain(AgentControlStoreError),
    ReceiptCorrupt(String),
    Driver(mongodb::error::Error),
}

/// An Agent with its control receipts and its parents, read together.
pub struct ControlSnapshot {
    pub row: Document,
    pub agent: Agent,
    pub receipts: StoredControlReceipts,
    pub worktree: Worktree,
    pub workspace: Workspace,
    pub sandbox: Sandbox,
}

/// The application's decoders for the rows that it still owns.
#[derive(Clone, Copy)]
pub struct LineageReaders {
    pub agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    pub sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
}

// formal: blocked — Read the Agent of a control, then its receipts and parents. | MongoDB driver | A missing Agent is not found, and the row is decoded before its lineage is read. | control_parents::a_control_reads_its_agent_and_then_every_parent
pub async fn load_control_snapshot(
    store: &CoreStore,
    readers: LineageReaders,
    target: &AgentControlTarget,
    session: &mut ClientSession,
    snapshot_read: bool,
) -> Result<ControlSnapshot, LineageError> {
    let id = target.agent_id.as_str();
    let document = read_row(&store.agents(), id, snapshot_read, session)
        .await?
        .ok_or(LineageError::Domain(AgentControlStoreError::NotFound))?;
    let agent = (readers.agent)(&document)
        .map_err(store_error)
        .map_err(LineageError::Domain)?;
    control_snapshot_from_row(
        store,
        readers,
        target,
        session,
        snapshot_read,
        document,
        agent,
    )
    .await
}

/// Read the receipts and the parents of an Agent that the caller has read already.
// formal: blocked — Check the target, then read the receipts, the Worktree, the Workspace and the Sandbox. | MongoDB driver and Layer 2 aggregates | Decided by agent_control_lineage::rules::target_refusal, agent_control_receipt::rules::receipts_ordered and agent_control_lineage::rules::parents_match. control_parents::a_missing_or_unreadable_parent_refuses_the_control and control_parents::only_unusable_receipts_are_told_apart check the stopped prefix. | control_parents::a_control_reads_its_agent_and_then_every_parent
pub async fn control_snapshot_from_row(
    store: &CoreStore,
    readers: LineageReaders,
    target: &AgentControlTarget,
    session: &mut ClientSession,
    snapshot_read: bool,
    document: Document,
    agent: Agent,
) -> Result<ControlSnapshot, LineageError> {
    check_target(&agent, target).map_err(LineageError::Domain)?;
    let receipts = read_control_receipts(&document, &agent).map_err(receipt_error)?;
    let row = read_row(
        &store.worktree_rows(),
        agent.worktree_id.as_str(),
        snapshot_read,
        session,
    )
    .await?;
    let worktree = parent(row.as_ref(), read_worktree, "agent worktree is missing")?;
    let row = read_row(
        &store.workspace_rows(),
        agent.workspace_id.as_str(),
        snapshot_read,
        session,
    )
    .await?;
    let workspace = parent(row.as_ref(), read_workspace, "agent workspace is missing")?;
    let row = read_row(
        &store.sandboxes(),
        agent.sandbox_id.as_str(),
        snapshot_read,
        session,
    )
    .await?;
    let sandbox = parent(row.as_ref(), readers.sandbox, "agent sandbox is missing")?;
    check_parents(&agent, &worktree, &workspace, &sandbox).map_err(LineageError::Domain)?;
    Ok(ControlSnapshot {
        row: document,
        agent,
        receipts,
        worktree,
        workspace,
        sandbox,
    })
}

// formal: blocked — Read one row by its identity on the caller's session. | MongoDB driver | Only a read outside a transaction names the snapshot read concern. | control_parents::a_control_reads_its_agent_and_then_every_parent
async fn read_row(
    rows: &Collection<Document>,
    id: &str,
    snapshot_read: bool,
    session: &mut ClientSession,
) -> Result<Option<Document>, LineageError> {
    let find = rows.find_one(doc! { "_id": id });
    let find = if snapshot_read {
        find.read_concern(ReadConcern::snapshot())
    } else {
        find
    };
    find.session(session).await.map_err(LineageError::Driver)
}

// formal: blocked — Decode a parent, and refuse a missing one with its text. | Layer 2 aggregates | The decoder is the caller's; its error keeps the mapping of an Agent control. | control_parents::a_missing_or_unreadable_parent_refuses_the_control
fn parent<T>(
    row: Option<&Document>,
    read: fn(&Document) -> Result<T, SandboxStoreError>,
    missing: &str,
) -> Result<T, LineageError> {
    let row = row.ok_or_else(|| LineageError::Domain(corrupt(missing)))?;
    read(row).map_err(store_error).map_err(LineageError::Domain)
}

// formal: blocked — Tell unusable receipts from every other refusal of a control. | Layer 2 control error | The verifier does not see the error; the test names every variant. | control_parents::only_unusable_receipts_are_told_apart
pub fn receipt_error(error: AgentControlStoreError) -> LineageError {
    match error {
        AgentControlStoreError::Corrupt(detail) => LineageError::ReceiptCorrupt(detail),
        other => LineageError::Domain(other),
    }
}
