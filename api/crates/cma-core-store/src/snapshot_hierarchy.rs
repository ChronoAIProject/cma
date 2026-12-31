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
use crate::{workspaces::read_workspace, worktrees::read_worktree};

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
    fn from(value: SandboxStoreError) -> Self {
        Self::Domain(value)
    }
}
impl From<mongodb::error::Error> for SnapshotError {
    fn from(value: mongodb::error::Error) -> Self {
        Self::Driver(value)
    }
}

impl Target<'_> {
    /// A snapshot session pins one cluster time across all reads without a transaction.
    pub fn uses_snapshot_session(&self, enabled: bool) -> bool {
        enabled && matches!(self, Target::Sandbox(_) | Target::Detail(_))
    }
}

/// Report the result of one attempt, or nothing when a fresh session has to repeat it.
pub fn settle_attempt<T>(result: Result<T, SnapshotError>) -> Option<Result<T, SandboxStoreError>> {
    match result {
        Ok(value) => Some(Ok(value)),
        Err(SnapshotError::Domain(error)) => Some(Err(error)),
        Err(SnapshotError::Driver(error)) if is_transient(&error) => None,
        Err(SnapshotError::Driver(error)) => Some(Err(unavailable(error))),
    }
}

pub fn retry_budget_exhausted() -> SandboxStoreError {
    SandboxStoreError::Unavailable("hierarchy snapshot retry budget exhausted".into())
}

/// Report whether a batch of Sandboxes has to be read.
pub fn batch_needs_read(ids: &[SandboxId]) -> Result<bool, SandboxStoreError> {
    if ids.is_empty() {
        return Ok(false);
    }
    if ids.len() > usize::from(MAX_PAGE_SIZE) {
        return Err(SandboxStoreError::InvalidPage);
    }
    Ok(true)
}

pub fn check_owner_page(page: &PageRequest) -> Result<(), SandboxStoreError> {
    if page.limit == 0 || page.limit > MAX_PAGE_SIZE {
        return Err(SandboxStoreError::InvalidPage);
    }
    Ok(())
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
        if agent.conversation.active_turn.is_some() && !task_started_at.contains_key(&agent.id) {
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
