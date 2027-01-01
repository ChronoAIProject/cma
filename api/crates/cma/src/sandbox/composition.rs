//! Shared production assembly for Sandbox, Workspace, and Agent workers.

use std::{sync::Arc, time::Duration};

use cma_sandbox_ops::{
    sandbox_worker_registration::register_sandbox_workers,
    sandbox_worker_registration_rules::SandboxWorkerRegistration,
    suggestion_worker::SuggestionWorker, title_budget::TitleBudget,
    title_scheduler::AgentTitleScheduler,
};
use layer2_core::budget::RequestBudget;
#[cfg(test)]
use layer2_core::sandbox::WorkspaceService;
use layer2_core::sandbox::{
    store::AgentLifecycleStore, suggestions::SuggestionStore, task_experience::TaskExperiencePolicy,
    AgentOperationService, AgentService, AgentTitleService, AgentUpdateRecorder,
    DurableAgentUpdateRecorder, SandboxPolicySource,
};
use layer3_adapter::SandboxAdapter;

#[cfg(test)]
use super::workspace_worker::DurableProfileWorkspaceProvisioner;
use super::{
    agent_scheduler::AgentScheduler,
    agent_skills::AgentSkillResolver,
    agent_worker::{
        support::effects::ScopedAgentOperations, AgentWorker, AgentWorkerConfig,
        AgentWorkerDependencies,
    },
    credential::{ManagedSandboxCredentials, SandboxCredentialController},
    funding::{FundingRenewalWorker, SandboxFundingAdapter},
    native_image_update::NativeImageUpdate,
    reconciliation::SandboxReconciler,
    scheduler::SandboxScheduler,
    scoped_sandbox_effects::{RetainedSandboxEffects, SandboxReceiver},
    title_worker::{AgentTitleWorker, TitleRuntimeEndpoint},
    worker::{
        SandboxReceiverCustody, SandboxWorker, SandboxWorkerConfig, SandboxWorkerDependencies,
        WorkspaceReceiverCustody,
    },
    workspace_worker::{WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies},
    LiveAgentRegistry,
};
use crate::shutdown::ShutdownCoordinator;
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};

pub(crate) struct SandboxLifecycleDependencies {
    pub store: Arc<MongoSandboxStore>,
    pub routing: crate::agent_manager::shard_router::DispatchRouting,
    pub workspace_admitted: Arc<tokio::sync::Notify>,
    pub pending_homes: Arc<crate::store::pending_launch_homes::PendingLaunchHomes>,
    pub adapter: Arc<dyn SandboxAdapter>,
    pub credentials: Arc<dyn SandboxCredentialController>,
    pub managed_credentials: Option<Arc<ManagedSandboxCredentials>>,
    pub credential_store: Arc<MongoSandboxCredentialStore>,
    pub sandbox_receiver: Arc<dyn SandboxReceiverCustody>,
    pub workspace_receiver: Arc<dyn WorkspaceReceiverCustody>,
    pub registry: Arc<LiveAgentRegistry>,
    #[cfg(test)]
    pub workspaces: Arc<WorkspaceService>,
    pub agents: Arc<AgentService>,
    pub operations: Arc<AgentOperationService>,
    pub policy: Arc<dyn SandboxPolicySource>,
    pub skills: Arc<dyn AgentSkillResolver>,
    pub title_runtime: Arc<dyn TitleRuntimeEndpoint>,
    pub title_budget: Arc<dyn TitleBudget>,
    pub funding: Arc<dyn SandboxFundingAdapter>,
}

pub(crate) struct SandboxLifecycleConfig {
    pub runtime_capacity: layer3_adapter::agent_sandbox::RuntimeCapacityConfig,
    pub concurrency: crate::concurrency::Limits,
    pub renewable_work: bool,
    pub workspace_prepare_observations: bool,
    pub ownership: Option<Arc<layer2_core::agent_ownership::OwnershipCoordinator>>,
    pub parent_not_ready_pacing_enabled: bool,
    pub inspection_refusal: Option<crate::config::InspectionRefusalControl>,
    pub startup_sibling_hold_enabled: bool,
    pub retry_single_marker_enabled: bool,
    pub work_retry_policy_enabled: bool,
    pub native_create_retry_enabled: bool,
    pub native_home_readiness_recheck_enabled: bool,
    pub reopen_output_refusal_enabled: bool,
    pub park_runtime_update_sandbox: Option<layer2_core::SandboxId>,
    pub cleanup_continuation_enabled: bool,
    pub owner_stop_settlement_enabled: bool,
    pub bounded_live_fragments: bool,
    pub quiet_output: Option<layer2_core::sandbox::AgentOutputCoalescePolicy>,
    pub incremental_text: bool,
    pub coordinated_ingress: bool,
    pub access_transport_migration: Option<crate::config::AgentAccessMigration>,
    pub managed_documents_enabled: bool,
    pub event_driven_reconciliation: bool,
    pub pace_idle_agent_reconciliation: bool,
    pub resume_agent_reconciliation: bool,
    pub stale_turn_reconciliation: bool,
    pub stale_turn_terminal: bool,
    pub skip_ineligible_reconciliation: bool,
    pub defer_foreign_reconciliation: bool,
    pub sandbox_reconciliation_reserved_lane: bool,
    pub runtime_policy: Arc<cma_runtime_policy::SnapshotCell>,
    pub home_policy: Option<layer3_adapter::HomeVolumePolicy>,
    pub execution: layer2_core::sandbox::ProvisioningExecution,
    pub holder: String,
    pub deployment_id: String,
    pub released: Arc<dyn layer3_adapter::ReleasedRuntimeSource>,
    pub title_model: String,
}

pub(crate) struct SandboxLifecycleComposition {
    inline_lifecycle: Option<crate::agent_lifecycle::LifecycleDrain>,
    reconciliation: SandboxReconciler,
    sandbox_worker: Arc<SandboxWorker>,
    sandbox: SandboxScheduler,
    retirement_wakes: Option<SandboxScheduler>,
    workspace: SandboxScheduler,
    agent: AgentScheduler,
    capacity_worker: Arc<AgentWorker>,
    capacity_recovery: Option<SandboxScheduler>,
    stale_turns: Option<super::stale_turn_reconciliation::Worker>,
    turn_timeouts: super::turn_timeout_worker::Worker,
    titles: AgentTitleScheduler,
    suggestions: Arc<SuggestionWorker>,
    updates: Arc<DurableAgentUpdateRecorder>,
    funding_renewal: FundingRenewalWorker,
}

impl SandboxLifecycleComposition {
    // formal: blocked — Bind each proved registration to its original concrete scheduler, supervisor and shutdown coordinator. | Tokio task and shutdown controllers | register_sandbox_workers | lifecycle_readiness::sandbox_worker_roster_keeps_the_original_order
    pub(crate) fn spawn(
        mut self,
        shutdown: &mut ShutdownCoordinator,
        workers: &crate::worker_supervision::Workers,
    ) {
        use SandboxWorkerRegistration::*;

        let mut turns = Some(self.turn_timeouts);
        let mut reconciliation = Some(self.reconciliation);
        let mut agents = Some(self.agent);
        let mut titles = Some(self.titles);
        let mut funding = Some(self.funding_renewal);
        let mut suggestions = Some(self.suggestions);
        let mut sandboxes = Some(self.sandbox);
        let mut workspaces = Some(self.workspace);

        register_sandbox_workers(
            self.inline_lifecycle.is_some(),
            self.capacity_recovery.is_some(),
            self.retirement_wakes.is_some(),
            self.stale_turns.is_some(),
            |kind| match kind {
                InlineLifecycle => shutdown.register_lifecycle(
                    self.inline_lifecycle
                        .take()
                        .expect("registered inline lifecycle"),
                ),
                AgentCapacityRecovery => {
                    let worker = self
                        .capacity_recovery
                        .take()
                        .expect("registered Agent capacity recovery");
                    let name = "agent_capacity_recovery";
                    shutdown.push(
                        name,
                        worker.spawn_supervised(shutdown.subscribe(), workers.get(name)),
                    );
                }
                SandboxRetirementWakes => {
                    let worker = self
                        .retirement_wakes
                        .take()
                        .expect("registered Sandbox retirement wakes");
                    let name = "sandbox_retirement_wakes";
                    shutdown.push(
                        name,
                        worker.spawn_supervised(shutdown.subscribe(), workers.get(name)),
                    );
                }
                AgentStaleTurnReconciliation => {
                    let worker = self
                        .stale_turns
                        .take()
                        .expect("registered stale Agent turns");
                    let name = "agent_stale_turn_reconciliation";
                    shutdown.push(name, worker.spawn(shutdown.subscribe(), workers.get(name)));
                }
                AgentTurnTimeout => {
                    let worker = turns.take().expect("register Agent turn timeout once");
                    let name = "agent_turn_timeout";
                    shutdown.push(name, worker.spawn(shutdown.subscribe(), workers.get(name)));
                }
                SandboxReconciliation => {
                    let worker = reconciliation
                        .take()
                        .expect("register Sandbox reconciliation once");
                    let name = "sandbox_reconciliation";
                    let signal = shutdown.subscribe();
                    shutdown.push(name, worker.spawn_supervised(signal, workers.get(name)));
                }
                Agents => {
                    let worker = agents.take().expect("register Agents once");
                    shutdown.push(
                        "agents",
                        worker.spawn_supervised(shutdown.subscribe(), workers.get("agents")),
                    );
                }
                AgentTitles => shutdown.push(
                    "agent_titles",
                    titles
                        .take()
                        .expect("register Agent titles once")
                        .spawn(shutdown.subscribe()),
                ),
                SandboxFundingRenewal => shutdown.push(
                    "sandbox_funding_renewal",
                    funding
                        .take()
                        .expect("register Sandbox funding renewal once")
                        .spawn(shutdown.subscribe()),
                ),
                AgentSuggestions => shutdown.push(
                    "agent_suggestions",
                    suggestions
                        .take()
                        .expect("register Agent suggestions once")
                        .spawn(shutdown.subscribe()),
                ),
                Sandboxes => {
                    let worker = sandboxes.take().expect("register Sandboxes once");
                    let signal = shutdown.subscribe();
                    shutdown.push(
                        "sandboxes",
                        worker.spawn_supervised(signal, workers.get("sandboxes")),
                    );
                }
                Workspaces => {
                    let worker = workspaces.take().expect("register Workspaces once");
                    let signal = shutdown.subscribe();
                    shutdown.push(
                        "workspaces",
                        worker.spawn_supervised(signal, workers.get("workspaces")),
                    );
                }
            },
        );
    }

    pub(crate) fn binding_diagnostics(&self) -> Arc<dyn crate::binding_diagnostics::LocalSource> {
        self.reconciliation.binding_diagnostics()
    }

    pub(crate) fn attach_reconciliation_wake(
        &mut self,
        wake: Arc<tokio::sync::Notify>,
        runtime_updates: Arc<crate::agent_manager::relay::RuntimeUpdateHandoff>,
    ) {
        self.reconciliation.attach_wake(wake);
        self.reconciliation
            .attach_runtime_update_handoff(runtime_updates);
    }

    pub(crate) fn install_warm_pool_v2(
        &self,
        deps: Arc<super::provision_pool_v2::ProvisionPoolV2Deps>,
    ) {
        self.reconciliation.set_skip_k8s_orphan_inventory(true);
        self.sandbox_worker.install_warm_pool_v2(deps);
    }

    pub(crate) fn register_inline_lifecycle(
        &mut self,
        drain: crate::agent_lifecycle::LifecycleDrain,
    ) {
        assert!(
            self.inline_lifecycle.is_none(),
            "lifecycle drain registered once"
        );
        self.inline_lifecycle = Some(drain);
    }

    pub(crate) fn new(
        dependencies: SandboxLifecycleDependencies,
        config: SandboxLifecycleConfig,
    ) -> Result<Self, String> {
        let shared = crate::background::shared();
        let reconciliation_budget = if config.sandbox_reconciliation_reserved_lane {
            shared
                .reserve(1)
                .ok_or("cannot reserve Sandbox reconciliation capacity before worker startup")?
        } else {
            shared
        };
        tracing::info!(
            reserved_lane = config.sandbox_reconciliation_reserved_lane,
            "sandbox reconciliation background scheduling configured"
        );
        let sandbox_admitted = Arc::clone(&dependencies.store.sandbox_admitted);
        let agent_admitted = Arc::clone(&dependencies.store.agent_admitted);
        let turn_timeouts = super::turn_timeout_worker::Worker::new(
            dependencies.store.clone(),
            config.ownership.clone(),
        );
        let stale_turns = if config.stale_turn_reconciliation {
            config.ownership.as_ref().map(|ownership| {
                super::stale_turn_reconciliation::Worker::new(
                    dependencies.store.clone(),
                    ownership.clone(),
                    dependencies.registry.clone(),
                    Some(dependencies.adapter.clone()),
                )
                .with_automatic_stops(config.stale_turn_terminal)
            })
        } else {
            None
        };
        let reconciliation = SandboxReconciler::new(
            dependencies.store.clone(),
            Arc::clone(&dependencies.adapter),
            Arc::clone(&dependencies.policy),
            config.deployment_id.clone(),
        )
        .with_dispatch_routing(
            dependencies.routing.clone(),
            dependencies.store.clone(),
            config.ownership.is_some(),
        )
        .with_background_work(crate::background::BackgroundWork::new(
            reconciliation_budget,
            "sandbox_reconciliation",
            Duration::from_secs(30),
            Duration::from_secs(15),
        ))
        .with_background_resumption(config.sandbox_reconciliation_reserved_lane)
        .with_runtime_policy(config.runtime_policy)
        .with_profile_agents(Arc::clone(&dependencies.agents))
        .with_platform_spend(dependencies.store.clone());
        let reconciliation = if config.sandbox_reconciliation_reserved_lane {
            reconciliation
        } else {
            // Workers start after provider verification. Hold one shared slot for
            // their first reconciliation attempt before other chains can take it.
            reconciliation.reserve_startup_attempt()?
        };
        let reconciliation = if dependencies.pending_homes.enabled() {
            reconciliation.with_pending_homes(dependencies.pending_homes.clone())
        } else {
            reconciliation
        };
        let updates = DurableAgentUpdateRecorder::with_incremental_output_policy(
            dependencies.store.clone(),
            dependencies.store.writer_policy.clone(),
            Some(dependencies.store.clone()),
            config.bounded_live_fragments,
            config.coordinated_ingress,
            config.quiet_output,
            config.incremental_text,
        );
        let registry = Arc::clone(&dependencies.registry);
        let suggestions = compose_suggestion_worker(
            dependencies.store.clone(),
            dependencies.store.clone(),
            dependencies.credentials.clone(),
            dependencies.title_runtime.clone(),
            config.title_model.clone(),
            dependencies.store.writer_policy.clone(),
            Some(dependencies.store.clone()),
        );
        let titles = AgentTitleScheduler::new(
            AgentTitleWorker::new(
                AgentTitleService::new(
                    dependencies.store.clone(),
                    format!("{}:title", config.holder),
                )
                .expect("the deployment worker holder is bounded and nonempty"),
                dependencies.store.clone(),
                Arc::clone(&dependencies.credentials),
                dependencies.title_runtime,
                config.title_model,
                dependencies.title_budget,
            )
            .with_request_budget(dependencies.store.clone()),
        );
        let workspace_worker = WorkspaceWorker::new(
            WorkspaceWorkerDependencies {
                store: dependencies.store.clone(),
                adapter: Arc::clone(&dependencies.adapter),
            },
            WorkspaceWorkerConfig::new(config.holder.clone(), config.deployment_id.clone())
                .with_execution(config.execution)
                .with_replicas(config.renewable_work)
                .with_prepare_observations(config.workspace_prepare_observations),
        );
        if config.renewable_work {
            // Multi-replica runtimes admit Workspace mutations only from their
            // acknowledged Sandbox owner.
            workspace_worker
                .install_sandbox_receiver(
                    Arc::clone(&dependencies.workspace_receiver),
                    dependencies.routing.clone(),
                )
                .map_err(|error| error.to_string())?;
        }
        let ownership_acquired = Arc::new(tokio::sync::Notify::new());
        if let Some(ownership) = &config.ownership {
            let registry_for_wake = Arc::clone(&dependencies.registry);
            let wake = Arc::clone(&ownership_acquired);
            let command_wake = dependencies.store.agent_turn_terminal.clone();
            ownership.install_acquired_wake(Arc::new(move |agent_id| {
                if !registry_for_wake.has_published_entry(agent_id) {
                    wake.notify_one();
                }
                let _ = command_wake.send(agent_id.clone());
            }));
        }
        let lazy_idle_attachments = Arc::new(super::live_agents::OnDemandAttachments::new(
            Arc::clone(&ownership_acquired),
        ));
        let scoped_agent_startup = config.ownership.is_some();
        let mut agent_config =
            AgentWorkerConfig::new(config.holder.clone(), config.deployment_id.clone())
                .with_parent_readiness(Arc::clone(&dependencies.store.agent_parent_ready))
                .with_command_wake(dependencies.store.agent_turn_terminal.clone())
                .with_lazy_idle_attachments(lazy_idle_attachments)
                .with_ownership(config.ownership.clone())
                .with_skip_ineligible_reconciliation(config.skip_ineligible_reconciliation)
                .with_defer_foreign_reconciliation(config.defer_foreign_reconciliation)
                .with_ownership_retry_hints(dependencies.store.ownership_retry_hints())
                .with_parent_not_ready_pacing(config.parent_not_ready_pacing_enabled)
                .with_startup_sibling_hold(config.startup_sibling_hold_enabled)
                .with_cleanup_continuation(config.cleanup_continuation_enabled)
                .with_retry_single_marker(config.retry_single_marker_enabled)
                .with_work_retry_policy(config.work_retry_policy_enabled)
                .with_managed_documents(config.managed_documents_enabled)
                .with_access_transport_migration(config.access_transport_migration);
        agent_config.owner_stop_settlement_enabled = config.owner_stop_settlement_enabled;
        agent_config.runtime_capacity = config.runtime_capacity;
        agent_config.concurrency = Some(config.concurrency);
        agent_config.inspection_refusal = config.inspection_refusal;
        let agent_worker = AgentWorker::new(
            AgentWorkerDependencies {
                store: dependencies.store.clone(),
                adapter: Arc::clone(&dependencies.adapter),
                skills: dependencies.skills,
                registry: Arc::clone(&dependencies.registry),
                updates: updates.clone(),
                operations: Arc::clone(&dependencies.operations),
            },
            agent_config,
        );
        if scoped_agent_startup {
            let startup_writes = dependencies
                .store
                .scoped_agent_startup_writes()
                .ok_or("Scoped Agent startup requires the Mongo ownership store")?;
            agent_worker
                .install_scoped_operations(
                    ScopedAgentOperations {
                        controls: agent_worker.mongo_controls(Arc::clone(&dependencies.store)),
                        connections: agent_worker.scoped_connections(dependencies.store.clone()),
                    },
                    startup_writes,
                    layer3_adapter::codex::CodexConfig::default(),
                )
                .map_err(|error| error.to_string())?;
        }
        let funding_renewal = FundingRenewalWorker::new(Arc::clone(&dependencies.funding));
        let image_update = NativeImageUpdate::new(
            dependencies.store.clone(),
            dependencies.adapter.clone(),
            dependencies.funding.clone(),
            dependencies.credentials.clone(),
            dependencies.credential_store.clone(),
            config.deployment_id.clone(),
        );
        let mut sandbox_config = SandboxWorkerConfig::with_policy_source(
            config.holder,
            config.deployment_id,
            config.released.snapshot().agent,
            dependencies.policy,
        )
        .with_released_runtime(config.released.clone())
        .with_execution(config.execution)
        .with_replicas(config.renewable_work)
        .with_work_retry_policy(config.work_retry_policy_enabled)
        .with_native_create_retry(config.native_create_retry_enabled)
        .with_home_policy(config.home_policy);
        sandbox_config.native_home_readiness_recheck_enabled =
            config.native_home_readiness_recheck_enabled;
        sandbox_config.reopen_output_refusal_enabled = config.reopen_output_refusal_enabled;
        sandbox_config.park_runtime_update_sandbox = config.park_runtime_update_sandbox;
        let sandbox_worker = SandboxWorker::new_with_funding(
            SandboxWorkerDependencies {
                store: dependencies.store.clone(),
                adapter: dependencies.adapter,
                credentials: dependencies.credentials,
                #[cfg(test)]
                workspaces: Arc::new(DurableProfileWorkspaceProvisioner::new(
                    dependencies.workspaces,
                    Arc::clone(&workspace_worker),
                )),
                registry,
            },
            sandbox_config,
            dependencies.funding,
        );
        if config.renewable_work {
            let ownership = config
                .ownership
                .ok_or("Renewable Sandbox work requires the generation ownership coordinator")?;
            sandbox_worker
                .install_lifecycle_renewal(ownership)
                .map_err(|error| error.to_string())?;
        }
        sandbox_worker
            .install_sealed_retirements(dependencies.store.clone())
            .map_err(|error| error.to_string())?;
        if let Some(credentials) = &dependencies.managed_credentials {
            sandbox_worker
                .install_managed_credential_maintenance(
                    credentials.clone(),
                    dependencies.credential_store.clone(),
                )
                .map_err(|error| error.to_string())?;
        }
        sandbox_worker
            .install_scoped_operations(
                dependencies.store.clone(),
                SandboxReceiver(dependencies.sandbox_receiver),
                RetainedSandboxEffects {
                    worker: Arc::downgrade(&sandbox_worker),
                    store: dependencies.store.clone(),
                    managed_credentials: dependencies.managed_credentials,
                    credential_store: dependencies.credential_store,
                    image_update,
                }
                .with_agent_worker(Arc::clone(&agent_worker)),
            )
            .map_err(|error| error.to_string())?;

        Ok(Self {
            inline_lifecycle: None,
            updates,
            reconciliation: reconciliation.with_revive_recovery_worker(sandbox_worker.clone()),
            sandbox_worker: Arc::clone(&sandbox_worker),
            sandbox: SandboxScheduler::new(sandbox_worker, dependencies.routing.clone())
                .with_admission_wake(sandbox_admitted)
                .with_retry_wake(Arc::clone(&dependencies.store.sandbox_retry_wake)),
            retirement_wakes: None,
            workspace: SandboxScheduler::for_workspaces(
                workspace_worker,
                dependencies.routing.clone(),
            )
            .with_admission_wake(dependencies.workspace_admitted),
            capacity_worker: agent_worker.clone(),
            capacity_recovery: None,
            stale_turns,
            turn_timeouts,
            agent: AgentScheduler::new(agent_worker, agent_admitted, dependencies.routing)
                .with_ownership_acquired_wake(ownership_acquired)
                .with_resumable_reconciliation(config.resume_agent_reconciliation)
                .with_idle_reconciliation_pacing(config.pace_idle_agent_reconciliation)
                .with_event_driven_reconciliation(
                    Arc::clone(&dependencies.store.agent_parent_ready),
                    config.event_driven_reconciliation,
                ),
            titles,
            funding_renewal,
            suggestions,
        })
    }

    pub(crate) fn live_updates(&self) -> Arc<DurableAgentUpdateRecorder> {
        self.updates.clone()
    }

    pub(crate) fn updates(&self) -> Arc<dyn AgentUpdateRecorder> {
        self.updates.clone()
    }

    pub(crate) fn capacity_recovery_commands(
        &mut self,
        store: Arc<MongoSandboxStore>,
        service: Arc<crate::store::agent_capacity_recovery::RecoveryService>,
    ) -> Arc<dyn layer2_core::sandbox::agent_capacity_recovery::commands::CapacityRecoveryCommands>
    {
        assert!(
            self.capacity_recovery.is_none(),
            "capacity recovery is assembled once"
        );
        self.capacity_recovery = Some(SandboxScheduler::for_capacity_recovery(
            super::capacity_scheduler::capacity_recovery_sweep(
                store,
                service.clone(),
                self.capacity_worker.clone(),
            ),
        ));
        self.capacity_worker
            .clone()
            .capacity_recovery_commands(service)
    }
}

// formal: blocked — Bind the existing lazy endpoint and scoped credential reads. | CMA title endpoint and SandboxCredentialController async traits | cma_sandbox_ops::suggestion_worker::SuggestionWorker::new | sandbox::suggestion_worker_tests::missing_or_replaced_custody_during_reservation_refuses_dispatch
pub(super) fn compose_suggestion_worker(
    store: Arc<dyn AgentLifecycleStore>,
    suggestions: Arc<dyn SuggestionStore>,
    credentials: Arc<dyn SandboxCredentialController>,
    runtime: Arc<dyn TitleRuntimeEndpoint>,
    model: String,
    writer_policy: Arc<TaskExperiencePolicy>,
    request_budget: Option<Arc<dyn RequestBudget>>,
) -> Arc<SuggestionWorker> {
    SuggestionWorker::new(
        store,
        suggestions,
        move |id, generation| {
            let credentials = Arc::clone(&credentials);
            Box::pin(async move { credentials.material(&id, generation).await })
        },
        move |sandbox| {
            let runtime = Arc::clone(&runtime);
            Box::pin(async move { runtime.endpoint(sandbox).await })
        },
        model,
        writer_policy,
        request_budget,
    )
}
