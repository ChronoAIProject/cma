use crate::agent_manager::shard_router::DispatchRouting;
use std::future::Future;
#[cfg(test)]
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use layer2_core::agent_ownership::{ScopedCandidate, ScopedCursor};
use layer2_core::sandbox::store::{
    RepositoryPreparationRuntime, SandboxStoreError, WorkspaceLifecycleStore,
    WorkspacePreparationCompletion,
};
use layer2_core::sandbox::{
    Sandbox, SandboxEventKind, SandboxStatus, Workspace, WorkspaceSource, WorkspaceStatus,
};
use layer2_core::{rfc3339_at, WorkspaceId};
use layer3_adapter::{RuntimeHandle, SandboxAdapter, WorkspaceSource as RuntimeWorkspaceSource};

use cma_operation_runner::workspace::parent::{
    workspace_parent_operation_matches, workspace_parent_witness, WorkspaceParentComparison,
    WorkspaceParentWitness, WorkspaceRuntimeWitness,
};

use cma_sandbox_ops::workspace_worker::{
    execution_rules::{
        scoped_workspace_member_matches, workspace_execution_route, WorkspaceExecutionRoute,
    },
    failure_observation::record_prepare_failure,
    failure_settlement::{reschedule_workspace, settle_workspace_failure, FailureSettlement},
    observations,
    prepared_transfer::{publish_prepared_transfer, PreparedTransferFailure},
    renewable_claim::{run_renewable_workspace, workspace_store_result},
    scoped_dispatch::{
        qualify_scoped_workspace_claim, read_scoped_workspace_candidates, run_scoped_workspace_page,
    },
    workspace_settlement::repository_preparation_evidence,
};

use self::support::{claimed_fence, failure, WorkerFailure};

#[path = "workspace_worker/owner_ports.rs"]
mod owner;
#[cfg(test)]
mod profile;
mod removal;
mod setup;
mod support;

#[cfg(test)]
pub(crate) use profile::DurableProfileWorkspaceProvisioner;

#[cfg(test)]
const WORK_BATCH_SIZE: u16 = 50;
type WorkspaceDueKey = (String, WorkspaceId);

pub(crate) struct WorkspaceWorkerDependencies {
    pub store: Arc<dyn WorkspaceLifecycleStore>,
    pub adapter: Arc<dyn SandboxAdapter>,
}

pub(crate) use cma_sandbox_ops::workspace_worker::config::WorkspaceWorkerConfig;

// formal: no decision — Borrow the legacy parent fields for the Runner's snapshot rule.
fn parent_witness(parent: &Sandbox) -> WorkspaceParentWitness<'_> {
    WorkspaceParentWitness {
        sandbox_id: parent.id.as_str(),
        owner: parent.owner.as_str(),
        status: parent.status,
        runtime: parent
            .runtime
            .as_ref()
            .map(|runtime| WorkspaceRuntimeWitness {
                boot_id: runtime.boot_id.as_deref(),
                runtime_id: &runtime.runtime_id,
                runtime_version: &runtime.runtime_version,
                provision_generation: runtime.provision_generation,
                bound_at: &runtime.bound_at,
            }),
        credential_generation: parent.credential.key_generation,
        runtime_high_water: parent.lifecycle.runtime_generation_high_water,
    }
}

// formal: core — Apply the Runner snapshot and numbered operation checks to both parent records. | parent_operation_requires_exact_custody_and_ignores_expiry
fn parent_authority_changed(original: &Sandbox, current: &Sandbox) -> bool {
    match workspace_parent_witness(parent_witness(original), parent_witness(current)) {
        WorkspaceParentComparison::Unrelated => false,
        WorkspaceParentComparison::Changed => true,
        WorkspaceParentComparison::CheckOperation => !workspace_parent_operation_matches(
            original.operation_lease(),
            current.operation_lease(),
        ),
    }
}

pub(crate) struct WorkspaceWorker {
    dependencies: WorkspaceWorkerDependencies,
    config: WorkspaceWorkerConfig,
    #[cfg(test)]
    due_after: tokio::sync::Mutex<Option<WorkspaceDueKey>>,
    scoped_due_after: tokio::sync::Mutex<Option<ScopedCursor<WorkspaceDueKey>>>,
    sandbox_receiver: std::sync::OnceLock<owner::WorkspaceSandboxReceiver>,
}

#[cfg(test)]
pub(crate) struct WorkspaceDrain {
    pub workspace: Workspace,
    pub executed_work: bool,
}

impl WorkspaceWorker {
    // formal: blocked — Supply the original cursor lock, placement snapshot and scoped worker. | Mutex, DispatchRouting and Workspace effects | WorkScope::accepts_cursor, workspace_dispatch_outcomes | workspace_config::dispatch_keeps_the_page_order_and_the_first_store_error
    pub(crate) async fn run_due_in(
        &self,
        now: SystemTime,
        routing: &DispatchRouting,
    ) -> Result<usize, SandboxStoreError> {
        run_scoped_workspace_page(
            now,
            async {
                let mut after = self.scoped_due_after.lock().await;
                let view = routing.snapshot(tokio::time::Instant::now());
                read_scoped_workspace_candidates(
                    self.dependencies.store.as_ref(),
                    view.as_ref().and_then(|view| view.work_scope()),
                    &mut after,
                    now,
                )
                .await
            },
            |candidate, at| async move { Box::pin(self.run_one_in(&candidate, at, routing)).await },
        )
        .await
    }

    // formal: blocked — Bind current placement and the original claimed Workspace. | DispatchRouting, Store futures and diagnostics | scoped_workspace_claim_matches, scoped_workspace_member_matches | workspace_config::scoped_dispatch_qualifies_the_original_store_claim
    async fn run_one_in(
        &self,
        candidate: &ScopedCandidate<Workspace>,
        now: SystemTime,
        routing: &DispatchRouting,
    ) -> Result<bool, SandboxStoreError> {
        let claiming = tokio::time::Instant::now();
        let Some(view) = routing.snapshot(claiming) else {
            return Ok(false);
        };
        let Some(scope) = view.work_scope().filter(|scope| scope.accepts(candidate)) else {
            return Ok(false);
        };
        let claim = self.dependencies.store.claim_workspace_work_in(
            &scope,
            candidate,
            rfc3339_at(now),
            rfc3339_at(now + self.config.lease_duration),
        );
        let Some(workspace) = qualify_scoped_workspace_claim(
            candidate,
            scope.member_instance_id,
            self.await_claim(claim),
        )
        .await?
        else {
            return Ok(false);
        };
        if let Some(diagnostics) =
            crate::sandbox::lifecycle_diagnostics::Operation::workspace(&workspace)
        {
            diagnostics.claimed();
        }
        let may_dispatch = || {
            routing
                .snapshot(tokio::time::Instant::now())
                .is_some_and(|view| {
                    view.work_scope().is_some_and(|current| {
                        scoped_workspace_member_matches(
                            scope.member_instance_id,
                            current.member_instance_id,
                        ) && current.accepts(candidate)
                    })
                })
        };
        if !may_dispatch() {
            return Ok(false);
        }
        self.run_renewable(workspace, now, claiming, &may_dispatch)
            .await
    }

    // formal: blocked — Run only the selected Workspace effect. | initialization and removal futures | workspace_execution_route | workspace_config::execution_route_uses_the_original_workspace_status
    async fn execute(
        &self,
        workspace: Workspace,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        match workspace_execution_route(workspace.status) {
            WorkspaceExecutionRoute::Initialize => self.initialize(workspace, now).await,
            WorkspaceExecutionRoute::Remove => self.remove(workspace, now).await,
            WorkspaceExecutionRoute::Conflict => Err(SandboxStoreError::Conflict),
        }
    }

    pub fn new(
        dependencies: WorkspaceWorkerDependencies,
        config: WorkspaceWorkerConfig,
    ) -> Arc<Self> {
        Arc::new(Self {
            dependencies,
            config,
            #[cfg(test)]
            due_after: tokio::sync::Mutex::new(None),
            scoped_due_after: tokio::sync::Mutex::new(None),
            sandbox_receiver: std::sync::OnceLock::new(),
        })
    }

    #[cfg(test)]
    pub async fn run_due(&self, now: SystemTime) -> Result<usize, SandboxStoreError> {
        let started = tokio::time::Instant::now();
        let due = {
            let mut after = self.due_after.lock().await;
            let (ids, next) = self
                .dependencies
                .store
                .due_workspace_work_after(&rfc3339_at(now), after.as_ref(), WORK_BATCH_SIZE)
                .await?;
            *after = next;
            ids
        };
        let mut completed = 0;
        let mut first_error = None;
        for id in due {
            let at = if self.config.renewable_work {
                now + started.elapsed()
            } else {
                now
            };
            match self.run_one(&id, at).await {
                Ok(true) => completed += 1,
                Ok(false) => {}
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        first_error.map_or(Ok(completed), Err)
    }

    /// Run one claimed workspace behind a boxed boundary so the scheduler and
    /// test callers do not inherit the full execution/renewal state machine.
    #[cfg(test)]
    pub fn run_one(
        &self,
        id: &WorkspaceId,
        now: SystemTime,
    ) -> Pin<Box<dyn Future<Output = Result<bool, SandboxStoreError>> + Send + '_>> {
        let id = id.clone();
        Box::pin(async move { self.run_one_inner(&id, now).await })
    }

    #[cfg(test)]
    async fn run_one_inner(
        &self,
        id: &WorkspaceId,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        let claiming = tokio::time::Instant::now();
        let claiming_work = self.dependencies.store.claim_workspace_work(
            id,
            &self.config.holder,
            rfc3339_at(now),
            rfc3339_at(now + self.config.lease_duration),
        );
        let Some(workspace) = self.await_claim(claiming_work).await? else {
            return Ok(false);
        };
        self.run_renewable(workspace, now, claiming, &|| true).await
    }

    // formal: blocked — Bind the original Store and diagnostic. | WorkspaceLifecycleStore and tracing | pin_workspace_execution | workspace_config::publishes_only_the_first_policy_under_the_original_claim
    pub(super) async fn pin_execution(
        &self,
        workspace: Workspace,
    ) -> Result<Workspace, SandboxStoreError> {
        cma_sandbox_ops::workspace_worker::execution_publication::publish_workspace_execution(
            self.dependencies.store.as_ref(),
            workspace,
            &self.config.holder,
            self.config.execution,
            |workspace, error| {
                tracing::debug!(
                    workspace_id = %workspace.id,
                    sandbox_id = %workspace.sandbox_id,
                    workspace_status = ?workspace.status,
                    claim_fence = workspace.work.lease.as_ref().map(|lease| lease.fence),
                    store_result = workspace_store_result(error),
                    "Workspace execution policy publication ended"
                );
            },
        )
        .await
    }

    // formal: blocked — Bind the original Workspace policy and effect callbacks. | Workspace Store futures | workspace_claim_pins_execution | workspace_config::renewable_dispatch_pins_the_policy_under_the_original_claim
    async fn run_renewable(
        &self,
        workspace: Workspace,
        now: SystemTime,
        claiming: tokio::time::Instant,
        may_dispatch: &(dyn Fn() -> bool + Sync),
    ) -> Result<bool, SandboxStoreError> {
        run_renewable_workspace(
            self.dependencies.store.as_ref(),
            workspace,
            now,
            claiming,
            may_dispatch,
            |workspace| self.pin_execution(workspace),
            |workspace, at| self.execute(workspace, at),
        )
        .await
    }

    async fn await_claim(
        &self,
        claim: impl Future<Output = Result<Option<Workspace>, SandboxStoreError>>,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        if self.config.renewable_work {
            tokio::time::timeout(
                Duration::from_secs(layer2_core::sandbox::store::WORK_RENEW_SECONDS),
                claim,
            )
            .await
            .map_err(|_| {
                SandboxStoreError::Unavailable("work acquisition acknowledgement timed out".into())
            })?
        } else {
            claim.await
        }
    }

    async fn runtime(
        &self,
        workspace: &Workspace,
    ) -> Result<(Sandbox, RuntimeHandle), WorkerFailure> {
        let sandbox = self
            .dependencies
            .store
            .get_sandbox(&workspace.sandbox_id)
            .await
            .map_err(|_| WorkerFailure::retryable("sandbox store unavailable"))?
            .ok_or_else(|| WorkerFailure::retryable("sandbox runtime is not ready"))?;
        let authorities = layer2_core::sandbox::store::WorkAuthority::current()
            .map_err(|_| WorkerFailure::retryable("Workspace work authority expired"))?;
        if authorities
            .iter()
            .filter_map(|authority| authority.parent())
            .any(|original| parent_authority_changed(original, &sandbox))
        {
            return Err(WorkerFailure::retryable(
                "Workspace parent runtime authority changed",
            ));
        }
        if sandbox.owner == workspace.owner
            && workspace.status == WorkspaceStatus::Preparing
            && sandbox.lifecycle.checkpoint_capture.is_none()
            && !sandbox.retirement_archive_pending()
            && matches!(
                sandbox.status,
                SandboxStatus::Retiring | SandboxStatus::Retired
            )
        {
            return Err(WorkerFailure::terminal(
                "workspace_parent_retired",
                "parent sandbox is retiring or retired",
            ));
        }
        if sandbox.owner != workspace.owner
            || sandbox.lifecycle.checkpoint_capture.is_some()
            || (sandbox.status != SandboxStatus::Active
                && !workspace.profile_bootstrap_runtime_matches(&sandbox))
            || !sandbox.credential.delivered
        {
            return Err(WorkerFailure::retryable("sandbox runtime is not ready"));
        }
        let inspection_started = std::time::Instant::now();
        let attached = super::runtime_attachment::adopt_bound_runtime(
            self.dependencies.adapter.as_ref(),
            &sandbox,
            &self.config.deployment_id,
        )
        .await;
        tracing::info!(
            workspace_id = %workspace.id,
            sandbox_id = %sandbox.id,
            workspace_status = ?workspace.status,
            elapsed_ms = inspection_started.elapsed().as_millis() as u64,
            succeeded = attached.is_ok(),
            "Workspace runtime inspection completed"
        );
        let attached = attached.map_err(failure)?;
        Ok((sandbox, attached))
    }
}

impl WorkspaceWorker {
    // formal: blocked — Bind the existing Workspace failure settlement and completion diagnostic to the exact prepared transfer. | WorkspaceLifecycleStore, sandbox adapter and lifecycle diagnostic | accepts_prepared_completion | sandbox::worker_tests::workspace_transfer_tests::workspace_transfer_publishes_once_after_one_inspection_without_replays
    pub(in crate::sandbox) async fn complete_prepared(
        &self,
        workspace: &Workspace,
        sandbox: &Sandbox,
        completed: WorkspacePreparationCompletion,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        use crate::sandbox::lifecycle_diagnostics::{End, Operation};

        let result = publish_prepared_transfer(
            self.dependencies.store.as_ref(),
            self.dependencies.adapter.as_ref(),
            &self.config.deployment_id,
            workspace,
            sandbox,
            completed,
        )
        .await?;
        match result {
            Ok(()) => Operation::workspace_finished(workspace, End::Succeeded),
            Err(refusal) => {
                let mut failure = match refusal {
                    PreparedTransferFailure::Inspection(error) => failure(error),
                    PreparedTransferFailure::InvalidReceipt => WorkerFailure::invalid_receipt(),
                };
                failure.retryable = true;
                self.handle_failure(workspace.clone(), failure, now).await?;
            }
        }
        Ok(())
    }
}

impl WorkspaceWorker {
    // formal: blocked — Supply the existing failure and no repository evidence to the Workspace settlement driver. | Workspace Store and failure diagnostic | workspace_failure_action | workspace_settlement::settlement_driver_keeps_retry_and_terminal_custody
    pub(super) async fn handle_failure(
        &self,
        workspace: Workspace,
        failure: WorkerFailure,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        self.settle_failure(workspace, failure, now, None).await
    }

    // formal: blocked — Carry the exact observed repository runtime into the same Workspace settlement. | Workspace Store and exact retained Sandbox snapshot | repository_failure_generation | workspace_settlement::terminal_repository_evidence_requires_the_current_initial_runtime
    pub(super) async fn handle_prepare_failure(
        &self,
        workspace: Workspace,
        failure: WorkerFailure,
        now: SystemTime,
        sandbox: &Sandbox,
    ) -> Result<(), SandboxStoreError> {
        let repository_runtime =
            repository_preparation_evidence(&workspace, sandbox, failure.class, failure.retryable)
                .map(Box::new);
        self.settle_failure(workspace, failure, now, repository_runtime)
            .await
    }

    // formal: blocked — Apply the original holder and ready time at the Store boundary. | Workspace Store and wall clock | workspace_retry_revision | workspace_settlement::settlement_driver_keeps_retry_and_terminal_custody
    pub(super) async fn reschedule(
        &self,
        workspace: Workspace,
        ready_at: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        reschedule_workspace(
            self.dependencies.store.as_ref(),
            workspace,
            &self.config.holder,
            ready_at,
        )
        .await
    }

    // formal: blocked — Record the provider observation before settlement and emit after committed terminal failure. | Workspace Store and lifecycle diagnostic | workspace_failure_action | workspace_settlement::settlement_driver_keeps_retry_and_terminal_custody
    async fn settle_failure(
        &self,
        mut workspace: Workspace,
        failure: WorkerFailure,
        now: SystemTime,
        repository_runtime: Option<Box<RepositoryPreparationRuntime>>,
    ) -> Result<(), SandboxStoreError> {
        use crate::sandbox::lifecycle_diagnostics::{End, Operation};

        record_prepare_failure(
            &mut workspace,
            failure.observation,
            self.config.prepare_observations,
            failure.retryable,
        );
        let diagnostic = settle_workspace_failure(
            self.dependencies.store.as_ref(),
            &self.config,
            workspace,
            now,
            FailureSettlement {
                failure: failure.typed(),
                retryable: failure.retryable,
                custody_deferred: failure.custody_deferred,
            },
            repository_runtime,
            Operation::workspace,
        )
        .await?;
        if let Some(diagnostic) = diagnostic {
            diagnostic.finished(End::Failed);
        }
        Ok(())
    }
}
