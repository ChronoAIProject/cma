//! Open the snapshot session or transaction of a hierarchy read and lend it to Core Store.
use std::sync::Arc;

use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_core_store::snapshot_hierarchy::{
    self, batch_needs_read, check_owner_page, retry_budget_exhausted, settle_attempt, TaskEvidence,
    WorkspaceRows, WorkspaceTaskReader,
};
pub(super) use cma_core_store::snapshot_hierarchy::{Reading, SnapshotError as Error, Target};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{store::SandboxStoreError, Agent, SandboxHierarchyRecord};
use layer2_core::{AgentId, SandboxId};
use mongodb::{bson::Document, ClientSession, Collection};
use std::collections::HashMap;

use super::super::{
    agent_task_status,
    agents::read_agent,
    read_transaction::{self, ReadStart},
    sandbox_mongo::{MongoSandboxStore, TRANSACTION_ATTEMPTS},
    sandboxes::read_sandbox,
    snapshot_collection::collection,
    workspaces::read_workspace,
};

mod agent_projection;
mod batch_page;
mod sandbox;

impl MongoSandboxStore {
    pub(crate) fn with_runtime_policy(
        mut self,
        policy: Arc<cma_runtime_policy::SnapshotCell>,
    ) -> Self {
        self.runtime_policy = Some(policy);
        self
    }

    #[cfg(test)]
    pub(crate) fn with_sandbox_agent_projection(mut self, enabled: bool) -> Self {
        self.sandbox_agent_projection = enabled;
        self
    }

    pub(crate) fn with_sandbox_batched_reads(mut self, enabled: bool) -> Self {
        self.sandbox_batched_reads = enabled;
        self
    }

    pub(crate) fn with_sandbox_snapshot_reads(mut self, enabled: bool) -> Self {
        self.sandbox_snapshot_reads = enabled;
        self
    }
}

pub(super) async fn read(
    store: &MongoSandboxStore,
    target: Target<'_>,
) -> Result<Reading, SandboxStoreError> {
    let snapshot_session = target.uses_snapshot_session(store.sandbox_snapshot_reads);
    for _ in 0..TRANSACTION_ATTEMPTS {
        let mut session = store
            .client
            .start_session()
            .snapshot(snapshot_session)
            .await
            .map_err(super::unavailable)?;
        if !snapshot_session {
            match read_transaction::start(&mut session, "hierarchy")
                .await
                .map_err(super::unavailable)?
            {
                ReadStart::Started => {}
                ReadStart::Retry => continue,
            }
        }
        let result = read_in_snapshot(store, &target, &mut session).await;
        // Snapshot sessions pin one atClusterTime across all reads without a
        // transaction or an abort checkout. Keep the rollout fallback unchanged.
        if !snapshot_session {
            let _ = session.abort_guarded().await;
        }
        if let Some(settled) = settle_attempt(result) {
            return settled;
        }
    }
    Err(retry_budget_exhausted())
}

pub(super) async fn read_batch(
    store: &MongoSandboxStore,
    ids: &[SandboxId],
) -> Result<Vec<Option<layer2_core::sandbox::SandboxDetailRecord>>, SandboxStoreError> {
    if !batch_needs_read(ids)? {
        return Ok(Vec::new());
    }
    for _ in 0..TRANSACTION_ATTEMPTS {
        let mut session = store
            .client
            .start_session()
            .snapshot(true)
            .await
            .map_err(super::unavailable)?;
        let result = batch_page::read(store, ids, &mut session).await;
        if let Some(settled) = settle_attempt(result) {
            return settled;
        }
    }
    Err(retry_budget_exhausted())
}

pub(super) async fn list_owner_details_page(
    store: &MongoSandboxStore,
    owner: &layer2_core::ids::SubjectId,
    status: Option<layer2_core::sandbox::SandboxStatus>,
    exclude_retired: bool,
    page: &layer2_core::sandbox::store::PageRequest,
) -> Result<
    Option<layer2_core::sandbox::store::Page<layer2_core::sandbox::SandboxSummaryLineageRecord>>,
    SandboxStoreError,
> {
    check_owner_page(page)?;
    for _ in 0..TRANSACTION_ATTEMPTS {
        let mut session = store
            .client
            .start_session()
            .snapshot(true)
            .await
            .map_err(super::unavailable)?;
        let result = batch_page::list_owner_details_once(
            store,
            owner,
            status,
            exclude_retired,
            page,
            &mut session,
        )
        .await;
        if let Some(settled) = settle_attempt(result) {
            return settled;
        }
    }
    Err(retry_budget_exhausted())
}

async fn read_in_snapshot(
    store: &MongoSandboxStore,
    target: &Target<'_>,
    session: &mut ClientSession,
) -> Result<Reading, Error> {
    match target {
        Target::Sandbox(id) => Ok(Reading::Sandbox(
            sandbox::read::<agent_projection::Complete>(store, id, session)
                .await?
                .map(Box::new),
        )),
        Target::Detail(id) => Ok(Reading::Detail(
            sandbox::read::<agent_projection::Projected>(store, id, session)
                .await?
                .map(|record| {
                    Box::new(layer2_core::sandbox::SandboxDetailRecord::Projected(record))
                }),
        )),
        Target::Workspace(id) => snapshot_hierarchy::read_workspace_hierarchy(
            WorkspaceRows {
                workspaces: &store.workspaces,
                worktrees: &store.worktrees,
                agents: &store.agents,
            },
            id,
            session,
            store,
        )
        .await
        .map(Reading::Workspace),
    }
}

impl WorkspaceTaskReader for MongoSandboxStore {
    fn read_agent(document: &Document) -> Result<Agent, SandboxStoreError> {
        read_agent(document)
    }

    fn evidence<'a>(
        &'a self,
        agents: &'a [Agent],
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<HashMap<AgentId, TaskEvidence>, SandboxStoreError>> {
        Box::pin(async move {
            let evidence = agent_task_status::read_workspace(self, agents, session).await?;
            Ok(evidence
                .into_iter()
                .map(|(id, read)| {
                    let evidence = TaskEvidence {
                        observation: read.observation,
                        activity_at: read.activity_at,
                        task_started_at: read.task_started_at,
                    };
                    (id, evidence)
                })
                .collect())
        })
    }

    fn active_start<'a>(
        &'a self,
        agent: &'a Agent,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<HashMap<AgentId, String>, SandboxStoreError>> {
        Box::pin(agent_task_status::active_starts(
            self,
            std::slice::from_ref(agent),
            session,
        ))
    }
}
