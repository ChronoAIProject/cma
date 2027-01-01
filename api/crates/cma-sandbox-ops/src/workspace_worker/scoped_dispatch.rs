//! Discover and execute Workspace work under its original placement.

use std::future::Future;
use std::time::SystemTime;

use layer2_core::{
    agent_ownership::{ScopedCandidate, ScopedCursor, WorkScope},
    rfc3339_at,
    sandbox::{
        store::{SandboxStoreError, WorkspaceLifecycleStore},
        Workspace,
    },
    WorkspaceId,
};
use tokio::time::Instant;

use super::execution_rules::{scoped_workspace_claim_matches, workspace_dispatch_outcomes};

type WorkspaceDueKey = (String, WorkspaceId);

const WORK_BATCH_SIZE: u16 = 50;

// formal: blocked — Pass only the matching placement cursor to the page read and save its returned cursor. | Workspace Store discovery and placement scope | The Domain WorkScope::accepts_cursor rule enforces the exact placement revision. | workspace_config::dispatch_keeps_the_page_order_and_the_first_store_error
pub async fn read_scoped_workspace_candidates(
    store: &dyn WorkspaceLifecycleStore,
    scope: Option<WorkScope<'_>>,
    after: &mut Option<ScopedCursor<WorkspaceDueKey>>,
    now: SystemTime,
) -> Result<Vec<ScopedCandidate<Workspace>>, SandboxStoreError> {
    let Some(scope) = scope else {
        *after = None;
        return Ok(Vec::new());
    };
    let cursor = after.as_ref().filter(|cursor| scope.accepts_cursor(cursor));
    let page = store
        .due_workspace_work_in(&scope, &rfc3339_at(now), cursor, WORK_BATCH_SIZE)
        .await?;
    *after = page.next;
    Ok(page.candidates)
}

// formal: blocked — Accept only the original candidate, Sandbox and scoped holder from the Store claim. | Workspace Store claim future | scoped_workspace_claim_matches decides exact identity and holder. | workspace_config::scoped_dispatch_qualifies_the_original_store_claim
pub async fn qualify_scoped_workspace_claim(
    candidate: &ScopedCandidate<Workspace>,
    member: &str,
    claim: impl Future<Output = Result<Option<Workspace>, SandboxStoreError>>,
) -> Result<Option<Workspace>, SandboxStoreError> {
    let Some(workspace) = claim.await? else {
        return Ok(None);
    };
    if !scoped_workspace_claim_matches(
        (candidate.id.id.as_str(), candidate.sandbox_id.as_str()),
        (workspace.id.as_str(), workspace.sandbox_id.as_str()),
        workspace
            .work
            .lease
            .as_ref()
            .map(|lease| lease.holder.as_str()),
        member,
    ) {
        return Err(SandboxStoreError::Corrupt(
            "Workspace claim changed identity or holder".into(),
        ));
    }
    Ok(Some(workspace))
}

// formal: blocked — Run each candidate in page order and report the earliest Store error or exact successful count. | Store and Workspace effect futures and Tokio clock | workspace_dispatch_outcomes selects the exact count and earliest error position over the full page. | workspace_config::dispatch_keeps_the_page_order_and_the_first_store_error
pub async fn run_scoped_workspace_page<Run>(
    now: SystemTime,
    read: impl Future<Output = Result<Vec<ScopedCandidate<Workspace>>, SandboxStoreError>>,
    mut run: impl FnMut(ScopedCandidate<Workspace>, SystemTime) -> Run,
) -> Result<usize, SandboxStoreError>
where
    Run: Future<Output = Result<bool, SandboxStoreError>>,
{
    let started = Instant::now();
    let candidates = read.await?;
    let mut results = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        results.push(run(candidate, now + started.elapsed()).await);
    }
    let (completed, failed) = workspace_dispatch_outcomes(&results);
    match failed {
        None => Ok(completed),
        Some(index) => results.swap_remove(index).map(|_| completed),
    }
}
