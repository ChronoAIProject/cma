//! Keep caller-owned snapshot settings and policy hooks for hierarchy pages.
use super::*;
use cma_core_store::snapshot_batch_page::{self, BatchPageCollections, SummaryReaders};
use layer2_core::{
    ids::SubjectId,
    sandbox::{
        store::{Page, PageRequest},
        SandboxDetailRecord, SandboxStatus, SandboxSummaryLineageRecord,
    },
};

#[path = "summary_sandbox.rs"]
mod summary_sandbox;

fn collections(store: &MongoSandboxStore) -> [Collection<Document>; 4] {
    [
        collection(&store.sandboxes, true),
        collection(&store.workspaces, true),
        collection(&store.worktrees, true),
        collection(&store.agents, true),
    ]
}

pub(super) async fn read(
    store: &MongoSandboxStore,
    ids: &[SandboxId],
    session: &mut ClientSession,
) -> Result<Vec<Option<SandboxDetailRecord>>, Error> {
    let [sandboxes, workspaces, worktrees, agents] = collections(store);
    snapshot_batch_page::read(
        &BatchPageCollections {
            sandboxes: &sandboxes,
            workspaces: &workspaces,
            worktrees: &worktrees,
            agents: &agents,
        },
        ids,
        session,
        read_sandbox,
        read_workspace,
    )
    .await
}

pub(super) async fn list_owner_details_once(
    store: &MongoSandboxStore,
    owner: &SubjectId,
    status: Option<SandboxStatus>,
    exclude_retired: bool,
    page: &PageRequest,
    session: &mut ClientSession,
) -> Result<Option<Page<SandboxSummaryLineageRecord>>, Error> {
    let [sandboxes, workspaces, worktrees, agents] = collections(store);
    snapshot_batch_page::list_owner_details_once(
        &BatchPageCollections {
            sandboxes: &sandboxes,
            workspaces: &workspaces,
            worktrees: &worktrees,
            agents: &agents,
        },
        page,
        session,
        || {
            crate::store::sandbox_quarantine::exclude(super::super::owner_filter(
                owner,
                status,
                exclude_retired,
                page.cursor.as_deref(),
            ))
        },
        crate::store::sandbox_mongo::RESOURCE_POLICIES,
        SummaryReaders {
            read_summary: summary_sandbox::read_summary_sandbox,
            validate_policy: super::super::validate_inventory_policy,
            require_workspace_schema: crate::store::work_schema::require,
        },
    )
    .await
}
