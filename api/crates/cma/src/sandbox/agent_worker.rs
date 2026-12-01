#[cfg(test)]
use std::collections::HashMap;
#[cfg(test)]
use std::future::Future;
#[cfg(test)]
use std::pin::Pin;
#[cfg(test)]
use std::sync::Mutex;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

#[cfg(test)]
use layer2_core::sandbox::store::AgentCreateAdmission;
use layer2_core::sandbox::store::{AgentLifecycleStore, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentOperationService, AgentUpdateRecorder, AgentWorkStep};
use layer2_core::{rfc3339_at, AgentId};
use layer3_adapter::SandboxAdapter;
#[cfg(test)]
use tokio::sync::Semaphore;

use super::agent_skills::AgentSkillResolver;
use super::live_agents::{DurableAgentConnectionLossHandler, LiveAgentRegistry};

mod acquisition_backoff;
mod attempt;
pub(super) use attempt::ScheduleOutcome;
#[cfg(test)]
mod attempt_timing;
mod capacity;
#[cfg(test)]
pub(crate) use capacity::reconnect::RecoveryReconnect;
pub(crate) use capacity::reconnect::{CapacityRecoveryReconnect, ReconnectAction};
mod cleanup;
mod cleanup_publication;
mod cleanup_retry;
#[cfg(test)]
pub(super) use cleanup_retry::same_cleanup_claim;
#[cfg(test)]
mod completion_lookup;
mod connection;
#[cfg(test)]
pub(in crate::sandbox) mod connection_output;
#[cfg(not(test))]
mod connection_output;
mod connection_recovery_progress;
mod connection_retry;
#[cfg(test)]
pub(super) use connection_recovery_progress::same_recovery_claim;
#[cfg(test)]
pub(in crate::sandbox) use connection_retry::same_connection_claim;
#[cfg(test)]
mod create_completion;
#[cfg(test)]
mod first_message;
#[cfg(test)]
mod first_message_publication;
mod inspection_park;
mod ledger_retry;
mod ledger_telemetry;
mod live_skills;
mod ownership_pacing;
#[cfg(test)]
mod prepared_open_ready;
#[cfg(test)]
mod prepared_replay;
mod reconcile;
#[cfg(test)]
mod restart;
#[cfg(test)]
mod restart_teardown;
pub(crate) use reconcile::ConnectionSweep;
#[cfg(test)]
mod startup;
mod startup_hold_work;
mod startup_holds;
#[cfg(test)]
mod startup_open;
#[cfg(test)]
mod startup_publication;
mod startup_support;
#[cfg(test)]
mod startup_timing;
mod startup_wait;
#[cfg(test)]
use startup_wait::WorkspaceWaitOutcome;
pub(in crate::sandbox) mod support;
use support::effects::ScopedAgentOperations;
pub(crate) use support::lifecycle_failure::{AgentStartupWriteCustody, AgentStartupWrites};
#[cfg(test)]
pub(super) use support::WorkerFailure;

const DEFAULT_LEASE: Duration = Duration::from_secs(18 * 60);
const DEFAULT_RETRY: Duration = Duration::from_secs(30);
const DEFAULT_OPEN_TIMEOUT: Duration = Duration::from_secs(120);
const DEFAULT_SIGN_IN_TIMEOUT: Duration = Duration::from_secs(17 * 60);
#[cfg(test)]
const CREATE_COMPLETION_ADMISSION_SLOTS: usize = 32;
#[cfg(test)]
const CREATE_COMPLETION_ADMISSION_TIMEOUT: Duration = Duration::from_millis(250);

#[cfg(test)]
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
    pub capture_delivery: Option<super::native_retirement_delivery::CaptureDelivery>,
    pub native_retirement_finality_enabled: bool,
    pub ownership_retry_hints: Option<Arc<dyn super::ownership_retry_hint::OwnershipRetryHints>>,
    pub retirement_reporter:
        Option<Arc<dyn crate::store::native_retirement_action::RetirementRecords>>,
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
    pub confirmed_open_close_enabled: bool,
    pub access_transport_migration: Option<crate::config::AgentAccessMigration>,
    pub managed_documents_enabled: bool,
    pub holder: String,
    pub deployment_id: String,
    pub lease_duration: Duration,
    pub retry_delay: Duration,
    pub open_timeout: Duration,
    pub sign_in_timeout: Duration,
    parent_readiness: Option<Arc<tokio::sync::Notify>>,
    command_wake: Option<tokio::sync::broadcast::Sender<AgentId>>,
}

impl AgentWorkerConfig {
    pub fn new(holder: impl Into<String>, deployment_id: impl Into<String>) -> Self {
        Self {
            capture_delivery: None,
            native_retirement_finality_enabled: false,
            retirement_reporter: None,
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
            confirmed_open_close_enabled: false,
            managed_documents_enabled: false,
            access_transport_migration: None,
            holder: holder.into(),
            deployment_id: deployment_id.into(),
            lease_duration: DEFAULT_LEASE,
            retry_delay: DEFAULT_RETRY,
            open_timeout: DEFAULT_OPEN_TIMEOUT,
            sign_in_timeout: DEFAULT_SIGN_IN_TIMEOUT,
            parent_readiness: None,
            command_wake: None,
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
}

#[cfg(test)]
#[derive(Clone, Copy)]
enum WorkExecution {
    Completed,
    WorkspaceWait(WorkspaceWaitOutcome),
}

#[cfg(test)]
impl From<()> for WorkExecution {
    fn from((): ()) -> Self {
        Self::Completed
    }
}

#[cfg(test)]
impl From<WorkspaceWaitOutcome> for WorkExecution {
    fn from(outcome: WorkspaceWaitOutcome) -> Self {
        Self::WorkspaceWait(outcome)
    }
}

pub(crate) struct AgentWorker {
    dependencies: AgentWorkerDependencies,
    config: AgentWorkerConfig,
    scoped_operations: OnceLock<RegisteredAgentOperations>,
    acquisition_backoff: acquisition_backoff::Backoff,
    startup_holds: Option<startup_holds::StartupHolds>,
    maintenance: reconcile::MaintenanceChecks,
    capacity_restart: Arc<OnceLock<Arc<dyn CapacityRecoveryReconnect>>>,
    #[cfg(test)]
    startup_timings: Mutex<HashMap<AgentId, startup_timing::StartupPhaseDurations>>,
    #[cfg(test)]
    completion_admission_slots: Arc<Semaphore>,
    #[cfg(test)]
    completion_admission_lookup: Mutex<Option<CompletionAdmissionLookup>>,
}

struct RegisteredAgentOperations {
    effects: Arc<dyn ScopedAgentOperations>,
    startup_writes: AgentStartupWrites,
    codex_config: layer3_adapter::codex::CodexConfig,
}

impl AgentWorker {
    pub fn new(dependencies: AgentWorkerDependencies, config: AgentWorkerConfig) -> Arc<Self> {
        let capacity_restart = Arc::new(OnceLock::new());
        dependencies.registry.install_connection_loss_handler(
            DurableAgentConnectionLossHandler::with_capacity_recovery(
                dependencies.store.clone(),
                capacity_restart.clone(),
            ),
        );
        Arc::new(Self {
            dependencies,
            startup_holds: config
                .startup_sibling_hold_enabled
                .then(startup_holds::StartupHolds::default),
            config,
            scoped_operations: OnceLock::new(),
            acquisition_backoff: acquisition_backoff::Backoff::default(),
            maintenance: reconcile::MaintenanceChecks::default(),
            capacity_restart,
            #[cfg(test)]
            startup_timings: Mutex::new(HashMap::new()),
            #[cfg(test)]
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
        effects: Arc<dyn ScopedAgentOperations>,
        mongo_client: mongodb::Client,
        agents: mongodb::Collection<mongodb::bson::Document>,
        startup_custody: Arc<dyn AgentStartupWriteCustody>,
        ownership: Arc<crate::store::agent_ownership::MongoAgentOwnership>,
        commands: Arc<crate::store::MongoSandboxStore>,
        codex_config: layer3_adapter::codex::CodexConfig,
    ) -> Result<(), SandboxStoreError> {
        self.scoped_operations
            .set(RegisteredAgentOperations {
                effects,
                startup_writes: AgentStartupWrites::new(
                    mongo_client,
                    agents,
                    startup_custody,
                    ownership,
                    commands,
                ),
                codex_config,
            })
            .map_err(|_| {
                SandboxStoreError::InvalidTransaction("Agent operation handlers already installed")
            })
    }

    #[cfg(test)]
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

    #[cfg(test)]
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

    #[cfg(test)]
    async fn execute(&self, agent: Agent, now: SystemTime) -> Result<(), SandboxStoreError> {
        self.execute_observed(agent, now).await.map(drop)
    }

    #[cfg(test)]
    async fn execute_observed(
        &self,
        agent: Agent,
        now: SystemTime,
    ) -> Result<WorkExecution, SandboxStoreError> {
        let started = tokio::time::Instant::now();
        if matches!(
            agent.work.step,
            AgentWorkStep::RemoveHome
                | AgentWorkStep::RemoveWorktree
                | AgentWorkStep::EnsureProcessClosed
        ) {
            return self
                .execute_with_retired_cleanup(agent, now, started)
                .await
                .map(WorkExecution::from);
        }
        let claimed = agent.clone();
        let result = self.execute_step(agent, now).await;
        let mut execution = WorkExecution::Completed;
        let result = result.map(|outcome| execution = outcome);
        self.finish_execution(&claimed, result, now, started)
            .await?;
        Ok(execution)
    }

    // Keep the cleanup path's parent records and publication futures out of
    // the common poll frame, including when the selected step is startup.
    #[cfg(test)]
    fn execute_with_retired_cleanup(
        &self,
        agent: Agent,
        now: SystemTime,
        started: tokio::time::Instant,
    ) -> impl Future<Output = Result<(), SandboxStoreError>> + Send + '_ {
        Box::pin(async move {
            let claimed = agent.clone();
            let preflight = self.prepare_retired_cleanup(&agent).await;
            let at = now + started.elapsed();
            let result = match preflight {
                Ok(Some(parents)) => self.complete_retired_cleanup(&agent, parents, at).await,
                Ok(None) => self.execute_step(agent, at).await.map(drop),
                Err(error) => return self.finish_cleanup_preflight(&agent, error, at).await,
            };
            self.finish_execution(&claimed, result, now, started).await
        })
    }

    pub(super) fn wake_command_scheduler(&self, agent_id: &AgentId) {
        if let Some(wake) = &self.config.command_wake {
            let _ = wake.send(agent_id.clone());
        }
    }

    #[cfg(test)]
    fn finish_execution<'a>(
        &'a self,
        claimed: &'a Agent,
        result: Result<(), SandboxStoreError>,
        now: SystemTime,
        started: tokio::time::Instant,
    ) -> impl Future<Output = Result<(), SandboxStoreError>> + Send + 'a {
        Box::pin(async move {
            let result = self
                .finish_capacity_attempt(claimed, result, now + started.elapsed())
                .await;
            let result = self
                .finish_cleanup_attempt(claimed, result, now + started.elapsed())
                .await;
            self.finish_interaction_step_attempt(claimed, result, now + started.elapsed())
                .await
        })
    }

    #[cfg(test)]
    pub(in crate::sandbox) async fn execute_claimed_for_test(
        &self,
        agent: Agent,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        self.execute(agent, now).await
    }

    #[cfg(test)]
    fn execute_step(
        &self,
        agent: Agent,
        now: SystemTime,
    ) -> Pin<Box<dyn Future<Output = Result<WorkExecution, SandboxStoreError>> + Send + '_>> {
        match agent.work.step {
            AgentWorkStep::InstallSkill => self.box_step(agent, now, Self::install_skill),
            AgentWorkStep::WaitForWorkspace => self.box_step(agent, now, Self::wait_for_workspace),
            AgentWorkStep::AddWorktree => self.box_step(agent, now, Self::add_worktree),
            AgentWorkStep::MaterializeHome => self.box_step(agent, now, Self::materialize_home),
            AgentWorkStep::OpenConversation => self.box_step(agent, now, Self::open_conversation),
            AgentWorkStep::PublishReady => self.box_step(agent, now, Self::publish_ready),
            AgentWorkStep::PublishConnection => self.box_step(agent, now, Self::publish_connection),
            AgentWorkStep::DispatchFirstMessage => {
                self.box_step(agent, now, Self::dispatch_first_message)
            }
            AgentWorkStep::FenceInteraction => self.box_step(agent, now, Self::fence_interaction),
            AgentWorkStep::CloseProcess => self.box_step(agent, now, Self::close_process),
            AgentWorkStep::PublishStopped => self.box_step(agent, now, Self::publish_stopped),
            AgentWorkStep::EnsureProcessClosed => {
                self.box_step(agent, now, Self::ensure_process_closed)
            }
            AgentWorkStep::RemoveHome => self.box_step(agent, now, Self::remove_home),
            AgentWorkStep::RemoveWorktree => self.box_step(agent, now, Self::remove_worktree),
            AgentWorkStep::PublishDeleted => self.box_step(agent, now, Self::publish_deleted),
            AgentWorkStep::RestartConversation => {
                self.box_step(agent, now, Self::restart_conversation)
            }
            AgentWorkStep::RestartTeardown => self.box_step(agent, now, Self::restart_teardown),
            AgentWorkStep::None => Box::pin(async { Err(SandboxStoreError::Conflict) }),
        }
    }

    // An unoptimized dispatcher that builds every future inline reserves
    // stack space for all of them even though it polls only the selected step.
    #[cfg(test)]
    #[inline(never)]
    fn box_step<'a, F, T>(
        &'a self,
        agent: Agent,
        now: SystemTime,
        step: impl FnOnce(&'a Self, Agent, SystemTime) -> F,
    ) -> Pin<Box<dyn Future<Output = Result<WorkExecution, SandboxStoreError>> + Send + 'a>>
    where
        F: Future<Output = Result<T, SandboxStoreError>> + Send + 'a,
        T: Into<WorkExecution>,
    {
        let future = step(self, agent, now);
        Box::pin(async move { future.await.map(Into::into) })
    }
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
}
