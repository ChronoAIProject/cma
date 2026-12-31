//! Read one Workspace hierarchy in a snapshot and decide how hierarchy snapshots are opened and repeated.

use std::collections::HashMap;

use cma_kit_mongo::transactions::is_transient;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::{PageRequest, SandboxStoreError, MAX_PAGE_SIZE};
use layer2_core::sandbox::{
    Agent, AgentTaskStatus, SandboxDetailRecord, SandboxHierarchyRecord, WorkspaceHierarchyRecord,
};
use layer2_core::{AgentId, SandboxId, WorkspaceId};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use crate::owner_hierarchy::unavailable;
use crate::snapshot_sandbox_read::read_children;
use crate::worktrees::rules::page_read_limit;
use crate::{workspaces::read_workspace, worktrees::read_worktree};

pub mod rules;
use rules::{
    active_start_is_missing, attempt_is_repeated, batch_read, snapshot_session_is_used,
    AttemptFailure, BatchRead, HierarchyTarget,
};

pub enum Target<'a> {
    Sandbox(&'a SandboxId),
    Detail(&'a SandboxId),
    Workspace(&'a WorkspaceId),
}
pub enum Reading {
    Sandbox(Option<Box<SandboxHierarchyRecord>>),
    Detail(Option<Box<SandboxDetailRecord>>),
    Workspace(Option<Box<WorkspaceHierarchyRecord>>),
}

/// Keep the driver error until the attempt is settled, because its labels decide a repetition.
#[derive(Debug)]
pub enum SnapshotError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}
impl From<SandboxStoreError> for SnapshotError {
    // formal: no decision — Keep the error in its variant.
    fn from(value: SandboxStoreError) -> Self {
        Self::Domain(value)
    }
}
impl From<mongodb::error::Error> for SnapshotError {
    // formal: no decision — Keep the error in its variant.
    fn from(value: mongodb::error::Error) -> Self {
        Self::Driver(value)
    }
}

impl Target<'_> {
    /// A snapshot session pins one cluster time across all reads without a transaction.
    // formal: core — Open a snapshot session for an enabled Sandbox read and a transaction for every other one. | MongoDB session options | Name the kind of the target. | snapshot_hierarchy::rules::snapshot_session_is_used
    pub fn uses_snapshot_session(&self, enabled: bool) -> bool {
        let target = match self {
            Target::Sandbox(_) => HierarchyTarget::Sandbox,
            Target::Detail(_) => HierarchyTarget::Detail,
            Target::Workspace(_) => HierarchyTarget::Workspace,
        };
        snapshot_session_is_used(enabled, target)
    }
}

/// Report the result of one attempt, or nothing when a fresh session has to repeat it.
// formal: core — Return a value or a lasting error and leave a transient failure to a fresh session. | MongoDB error labels | cma_kit_mongo::transactions::is_transient reads the labels. | snapshot_hierarchy::rules::attempt_is_repeated
pub fn settle_attempt<T>(result: Result<T, SnapshotError>) -> Option<Result<T, SandboxStoreError>> {
    let (failure, error) = match result {
        Ok(value) => return Some(Ok(value)),
        Err(SnapshotError::Domain(error)) => (AttemptFailure::Refused, error),
        Err(SnapshotError::Driver(error)) => {
            let transient = is_transient(&error);
            (AttemptFailure::Driver { transient }, unavailable(error))
        }
    };
    (!attempt_is_repeated(failure)).then_some(Err(error))
}

// formal: no decision — Report that no attempt gave a result.
pub fn retry_budget_exhausted() -> SandboxStoreError {
    SandboxStoreError::Unavailable("hierarchy snapshot retry budget exhausted".into())
}

/// Report whether a batch of Sandboxes has to be read.
// formal: core — Read a batch only when it names Sandboxes and stays within one page. | Sandbox identities | Count the identities. | snapshot_hierarchy::rules::batch_read
pub fn batch_needs_read(ids: &[SandboxId]) -> Result<bool, SandboxStoreError> {
    match batch_read(ids.len(), usize::from(MAX_PAGE_SIZE)) {
        BatchRead::Empty => Ok(false),
        BatchRead::Invalid => Err(SandboxStoreError::InvalidPage),
        BatchRead::Read => Ok(true),
    }
}

// formal: core — Refuse an owner page that is empty or above the page maximum. | page request | Only the bound is checked here. | worktrees::rules::page_read_limit
pub fn check_owner_page(page: &PageRequest) -> Result<(), SandboxStoreError> {
    page_read_limit(page.limit, MAX_PAGE_SIZE)
        .map(|_| ())
        .ok_or(SandboxStoreError::InvalidPage)
}

/// The Task evidence of one Agent, as the application derives it from the log.
pub struct TaskEvidence {
    pub observation: (AgentTaskStatus, Option<u64>),
    pub activity_at: Option<String>,
    pub task_started_at: Option<String>,
}

/// The application's Agent decoder and its log readers, on the caller's snapshot.
pub trait WorkspaceTaskReader: Sync {
    fn read_agent(document: &Document) -> Result<Agent, SandboxStoreError>;
    fn evidence<'a>(
        &'a self,
        agents: &'a [Agent],
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<HashMap<AgentId, TaskEvidence>, SandboxStoreError>>;
    fn active_start<'a>(
        &'a self,
        agent: &'a Agent,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<HashMap<AgentId, String>, SandboxStoreError>>;
}

pub struct WorkspaceRows<'a> {
    pub workspaces: &'a Collection<Document>,
    pub worktrees: &'a Collection<Document>,
    pub agents: &'a Collection<Document>,
}

// formal: core — Read a Workspace, its Worktrees, its Agents and their Task evidence in one snapshot. | MongoDB session | Look up the start of an active turn only when the evidence did not bring it. | snapshot_hierarchy::rules::active_start_is_missing
pub async fn read_workspace_hierarchy<R: WorkspaceTaskReader>(
    rows: WorkspaceRows<'_>,
    id: &WorkspaceId,
    session: &mut ClientSession,
    reader: &R,
) -> Result<Option<Box<WorkspaceHierarchyRecord>>, SnapshotError> {
    let Some(document) = rows
        .workspaces
        .find_one(doc! {"_id":id.as_str()})
        .max_time(std::time::Duration::from_secs(10))
        .session(&mut *session)
        .await?
    else {
        return Ok(None);
    };
    let workspace = read_workspace(&document)?;
    let worktrees = read_children::<_, SnapshotError>(
        rows.worktrees,
        doc! {"workspace_id":id.as_str()},
        None,
        session,
        read_worktree,
    )
    .await?;
    let agents = read_children::<_, SnapshotError>(
        rows.agents,
        doc! {"workspace_id":id.as_str()},
        None,
        session,
        R::read_agent,
    )
    .await?;
    let evidence = reader.evidence(&agents, session).await?;
    let mut task_statuses = HashMap::with_capacity(evidence.len());
    let mut task_turns = HashMap::with_capacity(evidence.len());
    let mut task_activity_at = HashMap::new();
    let mut task_started_at = HashMap::new();
    for (id, evidence) in evidence {
        let (status, turn) = evidence.observation;
        task_statuses.insert(id.clone(), status);
        task_turns.insert(id.clone(), turn);
        if let Some(at) = evidence.task_started_at {
            task_started_at.insert(id.clone(), at);
        }
        if let Some(at) = evidence.activity_at {
            task_activity_at.insert(id, at);
        }
    }
    for agent in &agents {
        if active_start_is_missing(
            agent.conversation.active_turn,
            task_started_at.get(&agent.id).map(String::as_str),
        ) {
            task_started_at.extend(reader.active_start(agent, session).await?);
        }
    }
    Ok(Some(Box::new(WorkspaceHierarchyRecord {
        task_statuses,
        task_turns,
        task_activity_at,
        task_started_at,
        workspace,
        worktrees,
        agents,
    })))
}
