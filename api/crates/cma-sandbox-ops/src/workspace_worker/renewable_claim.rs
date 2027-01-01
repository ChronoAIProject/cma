//! Run the renewable Workspace claim under its original parent and revision.

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use layer2_core::{
    rfc3339_at,
    sandbox::{
        store::{
            ClaimedWork, SandboxStoreError, WorkAuthority, WorkAuthorityFailure,
            WorkspaceLifecycleStore, WORK_LEASE_SECONDS, WORK_RENEW_SECONDS,
        },
        Workspace,
    },
};

use super::execution_rules::workspace_claim_pins_execution;

// formal: blocked — Renew the original Workspace claim before executing and use the pinned revision for later renewal. | Workspace Store, WorkAuthority task local, Tokio clocks, locks and atomic execution flag | workspace_claim_pins_execution qualifies the actual Workspace status and renewal returns the original Store result. | workspace_config::renewable_dispatch_pins_the_policy_under_the_original_claim
pub async fn run_renewable_workspace<Pin, Execute>(
    store: &dyn WorkspaceLifecycleStore,
    workspace: Workspace,
    now: SystemTime,
    claiming: tokio::time::Instant,
    may_dispatch: &(dyn Fn() -> bool + Sync),
    pin: impl FnOnce(Workspace) -> Pin + Send,
    execute: impl FnOnce(Workspace, SystemTime) -> Execute + Send,
) -> Result<bool, SandboxStoreError>
where
    Pin: Future<Output = Result<Workspace, SandboxStoreError>> + Send,
    Execute: Future<Output = Result<(), SandboxStoreError>> + Send,
{
    let parent = tokio::time::timeout(
        Duration::from_secs(WORK_RENEW_SECONDS),
        store.get_sandbox(&workspace.sandbox_id),
    )
    .await
    .map_err(|_| SandboxStoreError::Conflict)??
    .ok_or(SandboxStoreError::NotFound)?;
    let parent_fence = parent.work.lease.as_ref().map(|lease| lease.fence);
    let authority = WorkAuthority::new(
        ClaimedWork::Workspace(Box::new(workspace.clone())),
        claiming,
    )
    .with_parent(parent)?;
    // Keep the authority scope's stack frame bounded: workspace execution
    // is a large state machine and must not be embedded in the renewal loop.
    let executing = AtomicBool::new(false);
    let renewal_snapshot = tokio::sync::Mutex::new(workspace.clone());
    let work = Box::pin(async {
        if !may_dispatch() {
            return Ok(());
        }
        executing.store(true, Ordering::Relaxed);
        let workspace = {
            // The policy save advances the revision under the same numbered
            // claim. Renew against that revision only after the save commits.
            let mut snapshot = renewal_snapshot.lock().await;
            if workspace_claim_pins_execution(snapshot.status) {
                *snapshot = pin(snapshot.clone()).await?;
            }
            snapshot.clone()
        };
        execute(workspace, now).await
    });
    store.scope_workspace_publication(Box::pin(async {
            let result = authority
                .run_observed(work, || {
                    Box::pin(async {
                        let renewal = if executing.load(Ordering::Relaxed) {
                            "periodic"
                        } else {
                            "initial"
                        };
                        let remaining_ms = authority
                            .deadline()?
                            .saturating_duration_since(tokio::time::Instant::now())
                            .as_millis() as u64;
                        let workspace = renewal_snapshot.lock().await;
                        let at = now + claiming.elapsed();
                        let grant = store.renew_workspace_authority(
                                &workspace,
                                &rfc3339_at(at),
                                &rfc3339_at(at + Duration::from_secs(WORK_LEASE_SECONDS)),
                            )
                            .await?;
                        if let Some(grant) = &grant {
                            tracing::debug!(workspace_id = %workspace.id,
                                sandbox_id = %workspace.sandbox_id,
                                claim_fence = workspace.work.lease.as_ref().map(|lease| lease.fence),
                                parent_fence, renewal, remaining_ms,
                                valid_for_ms = grant.valid_for.as_millis() as u64,
                                "Workspace work authority renewed");
                        }
                        Ok(grant)
                    })
                })
                .await;
            result.map(|()| executing.load(Ordering::Relaxed)).map_err(|failure| {
                let outcome = match &failure {
                    WorkAuthorityFailure::Authority(_) => "authority_closed",
                    WorkAuthorityFailure::RenewalTimeout => "renewal_timeout",
                    WorkAuthorityFailure::RenewalRefused => "renewal_refused",
                    WorkAuthorityFailure::Renewal(_) => "renewal_error",
                    WorkAuthorityFailure::InvalidGrant(_) => "invalid_grant",
                    WorkAuthorityFailure::Execution(_) => "execution_error",
                };
                let error = failure.into_store_error();
                let store_result = workspace_store_result(Some(&error));
                tracing::warn!(
                    workspace_id = %workspace.id,
                    sandbox_id = %workspace.sandbox_id,
                    workspace_status = ?workspace.status,
                    claim_fence = workspace.work.lease.as_ref().map(|lease| lease.fence),
                    parent_fence,
                    execution_started = executing.load(Ordering::Relaxed),
                    outcome,
                    store_result,
                    "Workspace work ended without renewed publication authority"
                );
                error
            })
        }))
        .await
}

// formal: blocked — Keep committed, conflict, unavailable, not found and corrupt as their original diagnostic classes. | Legacy SandboxStoreError variants supplied by the Workspace Store | The older store type is opaque to Verus and remains qualified by the original variant boundary. | workspace_config::renewable_store_diagnostic_retains_original_classes
pub fn workspace_store_result(error: Option<&SandboxStoreError>) -> &'static str {
    match error {
        None => "committed",
        Some(SandboxStoreError::Conflict) => "conflict",
        Some(SandboxStoreError::Unavailable(_)) => "unavailable",
        Some(SandboxStoreError::NotFound) => "not_found",
        Some(SandboxStoreError::Corrupt(_)) => "corrupt",
        Some(_) => "other",
    }
}
