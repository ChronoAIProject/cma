use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

#[cfg(test)]
use layer2_core::rfc3339_at;
use layer2_core::sandbox::store::{AgentCreateAdmission, AgentStartupClaim};
use layer2_core::sandbox::store::{AgentLifecycleStore, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentOperationService, AgentUpdateRecorder};
use layer2_core::{AgentId, SandboxId};
use layer3_adapter::SandboxAdapter;
use tokio::sync::Semaphore;

use super::agent_skills::AgentSkillResolver;
use super::live_agents::{
    DurableAgentConnectionLossHandler, LiveAgentRegistry, OnDemandAttachments,
};

use cma_sandbox_ops::agent_worker::acquisition_backoff;
mod attempt;
pub(super) use attempt::ScheduleOutcome;
use cma_sandbox_ops::agent_worker::attempt_timing;
mod capacity;
#[cfg(test)]
pub(crate) use capacity::reconnect::RecoveryReconnect;
pub(crate) use capacity::reconnect::{CapacityRecoveryReconnect, ReconnectAction};
#[path = "agent_worker"]
mod cleanup {
    #[path = "control_ports.rs"]
    mod process;
}
#[cfg(test)]
pub(super) use cleanup_retry::same_cleanup_claim;
use cma_sandbox_ops::agent_worker::cleanup_retry;
#[path = "agent_worker/connection_composition.rs"]
mod connection;
mod prepared_connection_ports;
use cma_sandbox_ops::agent_worker::connection_recovery_progress;
#[path = "agent_worker/retained_connection_ports.rs"]
mod connection_retry;
use cma_sandbox_ops::agent_worker::create_completion;
pub(super) use connection_recovery_progress::same_recovery_observation;
#[path = "agent_worker/inspection_park_ports.rs"]
mod inspection_park;
use cma_sandbox_ops::agent_worker::ledger_telemetry;
mod live_skills;
use cma_sandbox_ops::agent_worker::open_concurrency;
#[cfg(test)]
mod prepared_open_ready;
#[cfg(test)]
pub(in crate::sandbox) mod prepared_replay;
mod reconcile;
mod restart_ports;
mod restart_rollback_ports;
use cma_sandbox_ops::agent_worker::{startup_hold_work, startup_holds};
pub(crate) use reconcile::ConnectionSweep;
#[cfg(test)]
mod startup_hold_binding_tests;
mod startup_support;
use cma_sandbox_ops::agent_worker::startup_timing;
#[cfg(test)]
pub(super) use startup_support::retained_attachment_settings;
pub(in crate::sandbox) mod support;
use support::effects::ScopedAgentOperations;
use support::lifecycle_failure::{AgentStartupPersistence, AgentStartupWrites};
#[cfg(test)]
pub(super) use support::WorkerFailure;

const DEFAULT_LEASE: Duration = Duration::from_secs(18 * 60);
const DEFAULT_RETRY: Duration = Duration::from_secs(30);
const DEFAULT_OPEN_TIMEOUT: Duration = Duration::from_secs(120);
const CREATE_COMPLETION_ADMISSION_SLOTS: usize = 32;

type CompletionAdmissionFuture =
    Pin<Box<dyn Future<Output = Result<Option<AgentCreateAdmission>, SandboxStoreError>> + Send>>;

#[cfg(test)]
type CompletionAdmissionLookup = Arc<dyn Fn(Agent) -> CompletionAdmissionFuture + Send + Sync>;

pub(crate) struct AgentWorkerDependencies {
    pub store: Arc<dyn AgentLifecycleStore>,
    pub adapter: Arc<dyn SandboxAdapter>,
    pub skills: Arc<dyn AgentSkillResolver>,
    pub registry: Arc<LiveAgentRegistry>,
    pub updates: Arc<dyn AgentUpdateRecorder>,
    pub operations: Arc<AgentOperationService>,
}

#[derive(Clone)]
pub(crate) struct AgentWorkerConfig {
    pub(super) runtime_capacity: layer3_adapter::agent_sandbox::RuntimeCapacityConfig,
    pub(super) concurrency: Option<crate::concurrency::Limits>,
    pub ownership_retry_hints: Option<Arc<dyn super::ownership_retry_hint::OwnershipRetryHints>>,
    pub ownership: Option<Arc<layer2_core::agent_ownership::OwnershipCoordinator>>,
    skip_ineligible_reconciliation: bool,
    defer_foreign_reconciliation: bool,
    pub parent_not_ready_pacing_enabled: bool,
    pub inspection_refusal: Option<crate::config::InspectionRefusalControl>,
    startup_sibling_hold_enabled: bool,
    pub retry_single_marker_enabled: bool,
    pub work_retry_policy_enabled: bool,
    pub cleanup_continuation_enabled: bool,
    pub owner_stop_settlement_enabled: bool,
    pub access_transport_migration: Option<crate::config::AgentAccessMigration>,
    pub managed_documents_enabled: bool,
    pub holder: String,
    pub deployment_id: String,
    pub lease_duration: Duration,
    pub retry_delay: Duration,
    pub open_timeout: Duration,
    parent_readiness: Option<Arc<tokio::sync::Notify>>,
    command_wake: Option<tokio::sync::broadcast::Sender<AgentId>>,
    pub(super) lazy_idle_attachments: Option<Arc<OnDemandAttachments>>,
}

impl AgentWorkerConfig {
    pub fn new(holder: impl Into<String>, deployment_id: impl Into<String>) -> Self {
        Self {
            runtime_capacity: Default::default(),
            concurrency: None,
            ownership: None,
            skip_ineligible_reconciliation: false,
            defer_foreign_reconciliation: false,
            ownership_retry_hints: None,
            parent_not_ready_pacing_enabled: false,
            inspection_refusal: None,
            startup_sibling_hold_enabled: false,
            retry_single_marker_enabled: false,
            work_retry_policy_enabled: false,
            cleanup_continuation_enabled: false,
            owner_stop_settlement_enabled: false,
            managed_documents_enabled: false,
            access_transport_migration: None,
            holder: holder.into(),
            deployment_id: deployment_id.into(),
            lease_duration: DEFAULT_LEASE,
            retry_delay: DEFAULT_RETRY,
            open_timeout: DEFAULT_OPEN_TIMEOUT,
            parent_readiness: None,
            command_wake: None,
            lazy_idle_attachments: None,
        }
    }

    pub(crate) fn with_access_transport_migration(
        mut self,
        value: Option<crate::config::AgentAccessMigration>,
    ) -> Self {
        self.access_transport_migration = value;
        self
    }

    pub(crate) fn with_ownership(
        mut self,
        ownership: Option<Arc<layer2_core::agent_ownership::OwnershipCoordinator>>,
    ) -> Self {
        self.ownership = ownership;
        self
    }

    pub(crate) fn with_ownership_retry_hints(
        mut self,
        hints: Option<Arc<dyn super::ownership_retry_hint::OwnershipRetryHints>>,
    ) -> Self {
        self.ownership_retry_hints = hints;
        self
    }

    // formal: no decision — Store the supplied scheduling option.
    pub(crate) fn with_parent_not_ready_pacing(mut self, enabled: bool) -> Self {
        self.parent_not_ready_pacing_enabled = enabled;
        self
    }

    pub(crate) fn with_managed_documents(mut self, enabled: bool) -> Self {
        self.managed_documents_enabled = enabled;
        self
    }

    pub(crate) fn with_skip_ineligible_reconciliation(mut self, enabled: bool) -> Self {
        self.skip_ineligible_reconciliation = enabled;
        self
    }

    pub(crate) fn with_defer_foreign_reconciliation(mut self, enabled: bool) -> Self {
        self.defer_foreign_reconciliation = enabled;
        self
    }

    pub(crate) fn with_startup_sibling_hold(mut self, enabled: bool) -> Self {
        self.startup_sibling_hold_enabled = enabled;
        self
    }

    pub(crate) fn with_retry_single_marker(mut self, enabled: bool) -> Self {
        self.retry_single_marker_enabled = enabled;
        self
    }

    pub(crate) fn with_work_retry_policy(mut self, enabled: bool) -> Self {
        self.work_retry_policy_enabled = enabled;
        self
    }

    pub(crate) fn with_cleanup_continuation(mut self, enabled: bool) -> Self {
        self.cleanup_continuation_enabled = enabled;
        self
    }

    pub(crate) fn with_parent_readiness(mut self, readiness: Arc<tokio::sync::Notify>) -> Self {
        self.parent_readiness = Some(readiness);
        self
    }

    pub(crate) fn with_command_wake(
        mut self,
        wake: tokio::sync::broadcast::Sender<AgentId>,
    ) -> Self {
        self.command_wake = Some(wake);
        self
    }

    pub(crate) fn with_lazy_idle_attachments(
        mut self,
        on_demand: Arc<OnDemandAttachments>,
    ) -> Self {
        self.lazy_idle_attachments = Some(on_demand);
        self
    }
}

pub(crate) struct AgentWorker {
    dependencies: AgentWorkerDependencies,
    config: AgentWorkerConfig,
    scoped_operations: OnceLock<RegisteredAgentOperations>,
    startup_discovery: tokio::sync::Mutex<attempt::StartupDiscovery>,
    acquisition_backoff: acquisition_backoff::Backoff,
    startup_holds: Option<startup_holds::StartupHolds>,
    maintenance: reconcile::MaintenanceChecks,
    foreign_reconcile_wake: Mutex<Option<tokio::time::Instant>>,
    capacity_restart: Arc<OnceLock<Arc<dyn CapacityRecoveryReconnect>>>,
    startup_timings: Mutex<HashMap<AgentId, startup_timing::StartupPhaseDurations>>,
    /// Exact consumed parks whose verified attachment is live here but whose retirement
    /// was not yet confirmed. Only this witness lets a sweep finish without the receiver.
    retained_retirements: Mutex<HashMap<AgentId, Arc<inspection_park::RetainedAttempt>>>,
    open_concurrency: open_concurrency::OpenConcurrencyGate,
    completion_admission_slots: Arc<Semaphore>,
    #[cfg(test)]
    completion_admission_lookup: Mutex<Option<CompletionAdmissionLookup>>,
}

struct RegisteredAgentOperations {
    effects: ScopedAgentOperations,
    startup_writes: Box<dyn AgentStartupPersistence>,
    codex_config: layer3_adapter::codex::CodexConfig,
}

impl AgentWorker {
    // formal: core — Supply the optional cache to the existing probe clock selection. | cma_sandbox_ops::agent_worker::startup_holds::StartupHolds::next_probe
    pub(in crate::sandbox) fn next_startup_probe(&self) -> Option<tokio::time::Instant> {
        self.startup_holds.as_ref()?.next_probe()
    }

    // formal: core — Pass the authenticated Adapter result and current clock into the hold cache. | cma_sandbox_ops::agent_worker::startup_holds::StartupHolds::observe
    pub(in crate::sandbox) fn observe_runtime_startup<T>(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
        started: tokio::time::Instant,
        result: &Result<T, layer3_adapter::AdapterError>,
    ) {
        if let Some(holds) = &self.startup_holds {
            holds.observe(sandbox, started, result, tokio::time::Instant::now());
        }
    }

    #[cfg(test)]
    pub(super) async fn due_with_startup_holds(
        &self,
        now: &str,
        limit: u16,
        cleanup: &std::collections::BTreeSet<AgentId>,
    ) -> Result<Vec<AgentId>, SandboxStoreError> {
        use layer2_core::sandbox::store::{AgentWorkDiscovery, StartupWorkFilter, MAX_PAGE_SIZE};

        if limit == 0 || limit > MAX_PAGE_SIZE {
            return Err(SandboxStoreError::InvalidPage);
        }
        let store = &self.dependencies.store;
        let cooldowns = self
            .acquisition_backoff
            .cooling(tokio::time::Instant::now());
        let mut filter = AgentWorkDiscovery {
            receiver_holds: cleanup,
            startup: StartupWorkFilter::All,
            acquisition_cooldowns: (!cooldowns.is_empty()).then_some(&cooldowns),
        };
        let Some(discovery) = self.startup_hold_discovery(limit).await else {
            return store.due_agent_work_filtered(now, limit, filter).await;
        };
        let mut ids = Vec::new();
        if let Some(sandbox) = &discovery.probe {
            filter.startup = StartupWorkFilter::Probe(sandbox);
            match store.due_agent_work_filtered(now, 1, filter).await {
                Ok(probe_ids) => ids = probe_ids,
                Err(_) => {
                    tracing::warn!(sandbox_id = %sandbox, "Agent startup probe discovery unavailable")
                }
            }
        }
        if ids.len() < usize::from(limit) {
            let remaining = limit - ids.len() as u16;
            filter.startup = if discovery.excluded.is_empty() {
                StartupWorkFilter::All
            } else {
                StartupWorkFilter::Exclude(&discovery.excluded)
            };
            let probe = ids.first().cloned();
            let ordinary = store
                .due_agent_work_filtered(now, remaining, filter)
                .await?;
            ids.extend(ordinary.into_iter().filter(|id| Some(id) != probe.as_ref()));
        }
        Ok(ids)
    }

    // formal: blocked — Bind the original Store read to the startup hold refresh driver. | Store future | cma_sandbox_ops::agent_worker::startup_hold_work::startup_hold_discovery | startup_hold_sweep::refresh_observes_original_parent_before_returning_discovery
    async fn startup_hold_discovery(&self, limit: u16) -> Option<startup_holds::Discovery> {
        let store = self.dependencies.store.as_ref();
        startup_hold_work::startup_hold_discovery(
            self.startup_holds.as_ref(),
            limit,
            |id| async move { store.get_sandbox(&id).await },
        )
        .await
    }

    // formal: blocked — Bind the original Agent and Sandbox reads to startup hold admission. | Store futures | cma_sandbox_ops::agent_worker::startup_hold_work::startup_hold_admission | startup_hold_sweep::startup_hold_admission_checks_the_original_deadline_and_parent
    async fn startup_admission(
        &self,
        id: &AgentId,
        now: SystemTime,
    ) -> startup_holds::Admission<'_> {
        let store = self.dependencies.store.as_ref();
        startup_hold_work::startup_hold_admission(
            self.startup_holds.as_ref(),
            id,
            now,
            async { store.get_agent(id).await },
            |parent| async move { store.get_sandbox(&parent).await },
        )
        .await
    }

    // formal: blocked — Use the existing optional test lookup or the concrete Store read. | Test mutex and AgentLifecycleStore | create_completion_tests::admission_lookup_saturation_keeps_ready_path_nonwaiting_and_falls_back_once
    fn completion_admission(&self, agent: Agent) -> CompletionAdmissionFuture {
        #[cfg(test)]
        if let Some(lookup) = self
            .completion_admission_lookup
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
        {
            return lookup(agent);
        }
        let store = self.dependencies.store.clone();
        Box::pin(async move { store.agent_create_admission(&agent).await })
    }

    #[cfg(test)]
    pub(crate) fn set_completion_admission_lookup<F, Fut>(&self, lookup: F)
    where
        F: Fn(Agent) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Option<AgentCreateAdmission>, SandboxStoreError>>
            + Send
            + 'static,
    {
        let lookup: CompletionAdmissionLookup = Arc::new(move |agent| Box::pin(lookup(agent)));
        *self
            .completion_admission_lookup
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(lookup);
    }

    #[cfg(test)]
    pub(crate) fn schedule_completion_event_for_test(&self, agent: Agent) {
        cma_sandbox_ops::agent_worker::completion_lookup::schedule_completion_event(
            &self.completion_admission_slots,
            |agent| self.completion_admission(agent),
            agent,
            "ordinary",
            "unknown",
            create_completion::CompletionTiming {
                admission_ms: None,
                admitted_desktop: None,
                admitted_machine_included: None,
                ready_at: SystemTime::now(),
                publish_ready_ms: 0,
                startup_phases: None,
            },
        );
    }

    // formal: blocked — Bind the worker phase read and the original lazy Store lookup. | AgentLifecycleStore and Tokio semaphore | first_ready_completion and completion_lookup_result | completion_lookup::ready_lookup_keeps_the_first_publication_and_semaphore_gates
    fn startup_ready_committed(
        &self,
        claim: &AgentStartupClaim,
        publication_started: tokio::time::Instant,
    ) {
        cma_sandbox_ops::agent_worker::ready_completion_lookup::schedule_startup_completion(
            &claim.agent,
            &claim.sandbox,
            publication_started,
            &self.completion_admission_slots,
            |agent| self.take_startup_timing(agent),
            |agent| self.completion_admission(agent),
        );
    }

    // formal: core — Pass the existing Agent Store, acquisition coordinator, placement target and backoff state. | cma_sandbox_ops::agent_worker::acquisition::acquire_pending_work
    async fn acquire_pending_work(
        &self,
        coordinator: &layer2_core::agent_ownership::OwnershipCoordinator,
        target: &layer2_core::agent_ownership::AgentPlacementTarget,
    ) -> Result<
        Option<Arc<layer2_core::agent_ownership::Authority>>,
        layer2_core::agent_ownership::OwnershipError,
    > {
        cma_sandbox_ops::agent_worker::acquisition::acquire_pending_work(
            &self.acquisition_backoff,
            self.dependencies.store.as_ref(),
            coordinator,
            target,
        )
        .await
    }

    pub fn new(dependencies: AgentWorkerDependencies, config: AgentWorkerConfig) -> Arc<Self> {
        let capacity_restart = Arc::new(OnceLock::new());
        dependencies.registry.install_connection_loss_handler(
            DurableAgentConnectionLossHandler::with_capacity_and_on_demand(
                dependencies.store.clone(),
                capacity_restart.clone(),
                config.lazy_idle_attachments.clone(),
                config.command_wake.clone(),
            ),
        );
        Arc::new(Self {
            dependencies,
            open_concurrency: open_concurrency::OpenConcurrencyGate::new(config.runtime_capacity)
                .with_settings(config.concurrency.clone()),
            startup_holds: config
                .startup_sibling_hold_enabled
                .then(startup_holds::StartupHolds::default),
            config,
            scoped_operations: OnceLock::new(),
            startup_discovery: tokio::sync::Mutex::default(),
            acquisition_backoff: acquisition_backoff::Backoff::default(),
            maintenance: reconcile::MaintenanceChecks::default(),
            foreign_reconcile_wake: Mutex::new(None),
            capacity_restart,
            startup_timings: Mutex::new(HashMap::new()),
            retained_retirements: Mutex::new(HashMap::new()),
            completion_admission_slots: Arc::new(Semaphore::new(CREATE_COMPLETION_ADMISSION_SLOTS)),
            #[cfg(test)]
            completion_admission_lookup: Mutex::new(None),
        })
    }

    #[allow(
        dead_code,
        reason = "C3b and C3f register the durable Agent operations"
    )]
    pub(crate) fn install_scoped_operations(
        &self,
        effects: ScopedAgentOperations,
        startup_writes: AgentStartupWrites,
        codex_config: layer3_adapter::codex::CodexConfig,
    ) -> Result<(), SandboxStoreError> {
        self.install_agent_persistence(effects, Box::new(startup_writes), codex_config)
    }

    pub(in crate::sandbox) fn install_agent_persistence(
        &self,
        effects: ScopedAgentOperations,
        startup_writes: Box<dyn AgentStartupPersistence>,
        codex_config: layer3_adapter::codex::CodexConfig,
    ) -> Result<(), SandboxStoreError> {
        self.scoped_operations
            .set(RegisteredAgentOperations {
                effects,
                startup_writes,
                codex_config,
            })
            .map_err(|_| {
                SandboxStoreError::InvalidTransaction("Agent operation handlers already installed")
            })
    }

    async fn acquire_open_permits(
        &self,
        sandbox_id: &SandboxId,
    ) -> open_concurrency::OpenConcurrencyPermits {
        self.open_concurrency.acquire(sandbox_id).await
    }

    fn retain_startup_timing(
        &self,
        agent: &AgentId,
        timing: startup_timing::StartupPhaseDurations,
    ) {
        let mut timings = match self.startup_timings.lock() {
            Ok(timings) => timings,
            Err(poisoned) => {
                tracing::error!("agent startup timing state was poisoned; recovering it");
                poisoned.into_inner()
            }
        };
        // Startup phase timing is deliberately process-local. Bound this
        // cache so abandoned or failed creates cannot grow it without limit;
        // an eviction leaves the eventual event explicitly phase-partial.
        if timings.len() >= 1024 && !timings.contains_key(agent) {
            if let Some(oldest) = timings.keys().next().cloned() {
                timings.remove(&oldest);
            }
        }
        timings.insert(agent.clone(), timing);
    }

    fn take_startup_timing(
        &self,
        agent: &AgentId,
    ) -> Option<startup_timing::StartupPhaseDurations> {
        let mut timings = match self.startup_timings.lock() {
            Ok(timings) => timings,
            Err(poisoned) => {
                tracing::error!("agent startup timing state was poisoned; recovering it");
                poisoned.into_inner()
            }
        };
        timings.remove(agent)
    }

    #[cfg(test)]
    pub(crate) async fn due_work(
        &self,
        now: SystemTime,
        limit: u16,
    ) -> Result<Vec<AgentId>, SandboxStoreError> {
        let holds = match &self.config.ownership {
            Some(coordinator) => coordinator.background_cleanup_holds().await,
            None => Default::default(),
        };
        self.due_with_startup_holds(&rfc3339_at(now), limit, &holds)
            .await
    }

    pub(super) fn defer_idle_ready(
        &self,
        candidate: &layer2_core::sandbox::store::AgentConnectionRecoveryCandidate,
    ) -> bool {
        self.config
            .lazy_idle_attachments
            .as_ref()
            .is_some_and(|on_demand| {
                !candidate.active_work && !on_demand.is_requested(&candidate.agent_id)
            })
    }

    pub(super) fn clear_on_demand_attachment(&self, agent_id: &AgentId) {
        if let Some(on_demand) = &self.config.lazy_idle_attachments {
            on_demand.clear(agent_id);
        }
    }

    pub(super) fn wake_command_scheduler(&self, agent_id: &AgentId) {
        if let Some(wake) = &self.config.command_wake {
            let _ = wake.send(agent_id.clone());
        }
    }

    pub(super) fn set_foreign_reconcile_wake(&self, earliest: Option<tokio::time::Instant>) {
        const MARGIN: Duration = Duration::from_millis(50);
        let wake = earliest.and_then(|deadline| {
            let floor = tokio::time::Instant::now() + MARGIN;
            deadline.checked_add(MARGIN).map(|at| at.max(floor))
        });
        *self.foreign_reconcile_wake.lock().unwrap() = wake;
    }

    pub(in crate::sandbox) fn take_foreign_reconcile_wake(&self) -> Option<tokio::time::Instant> {
        self.foreign_reconcile_wake.lock().unwrap().take()
    }

    #[cfg(test)]
    pub(in crate::sandbox) async fn execute_claimed_for_test(
        &self,
        observed: Agent,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let current = self.dependencies.store.get_agent(&observed.id).await?;
        if current.as_ref() != Some(&observed) {
            return Err(SandboxStoreError::Conflict);
        }
        match self.run_one(&observed.id, now).await? {
            true => Ok(()),
            false => Err(SandboxStoreError::Conflict),
        }
    }

    #[cfg(test)]
    pub(in crate::sandbox) async fn execute_numbered_startup_for_test(
        &self,
        claim: layer2_core::sandbox::store::AgentStartupClaim,
        authority: &Arc<layer2_core::agent_ownership::Authority>,
    ) -> Result<super::worker::fenced_timeout::Outcome, super::worker::fenced_timeout::ExecError>
    {
        let claim = support::effects::AgentOperationClaim::from_startup(claim)?;
        let operations = self
            .scoped_operations
            .get()
            .ok_or_else(attempt::scoped_store_unavailable)?;
        let is_current = || authority.is_current();
        numbered_startup_for_test(self, &claim, operations, authority, &is_current)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
    }
}

#[cfg(test)]
type NumberedStartupRun = Result<
    Result<super::worker::fenced_timeout::Outcome, super::worker::fenced_timeout::ExecError>,
    layer2_core::agent_ownership::OwnershipError,
>;

/// Build the numbered startup and its authority scope in this synchronous
/// frame and pin both on the heap, so the awaiting fixture frame keeps only a
/// pointer. Boxing inside the async caller would still reserve their
/// construction temporaries on its stack.
#[cfg(test)]
fn numbered_startup_for_test<'a>(
    worker: &'a AgentWorker,
    claim: &'a support::effects::AgentOperationClaim,
    operations: &'a RegisteredAgentOperations,
    authority: &'a Arc<layer2_core::agent_ownership::Authority>,
    is_current: &'a (dyn Fn() -> bool + Sync),
) -> futures_util::future::LocalBoxFuture<'a, NumberedStartupRun> {
    let effect = Box::pin(claim.execute(worker, operations, is_current));
    Box::pin(authority.run(effect))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completion_admission_slots_are_bounded_and_nonwaiting() {
        let slots = Arc::new(Semaphore::new(CREATE_COMPLETION_ADMISSION_SLOTS));
        let mut permits = Vec::new();
        for _ in 0..CREATE_COMPLETION_ADMISSION_SLOTS {
            permits.push(Arc::clone(&slots).try_acquire_owned().unwrap());
        }
        assert!(Arc::clone(&slots).try_acquire_owned().is_err());
        drop(permits.pop());
        assert!(Arc::clone(&slots).try_acquire_owned().is_ok());
    }

    #[tokio::test]
    async fn on_demand_attachments_request_wakes_and_clears_idle_agents() {
        let wake = Arc::new(tokio::sync::Notify::new());
        let on_demand = OnDemandAttachments::new(Arc::clone(&wake));
        let idle = AgentId("agt_idle_revived".into());
        assert!(!on_demand.is_requested(&idle));
        on_demand.request(&idle);
        assert!(on_demand.is_requested(&idle));
        tokio::time::timeout(Duration::from_millis(50), wake.notified())
            .await
            .expect("on-demand attachment request wakes reconciliation");
        on_demand.clear(&idle);
        assert!(!on_demand.is_requested(&idle));
    }
}
