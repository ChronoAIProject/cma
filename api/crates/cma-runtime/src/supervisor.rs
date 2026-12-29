use crate::bridge::Bridge;
use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::paths::path_is_directory;
use crate::upstream::{CredentialHolder, PreparedProxies};
use crate::writer_fence::SupervisorBoundary;
use cma_runtime_wire::agent::{AgentLaunch, AgentSlot};
use layer3_adapter::wire::{
    v4::{BootstrapPreparedRuntimePayload, BootstrapPreparedRuntimeReceipt},
    RequestFrame, ResponseFrame,
};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock};

const MAX_AGENT_SLOTS: usize = 16;

#[path = "supervisor_agent.rs"]
mod agent;
#[path = "supervisor_agent_process.rs"]
mod agent_process;
#[path = "supervisor_agent_recovery.rs"]
mod agent_recovery;
#[path = "supervisor_agent_resources.rs"]
mod agent_resources;
#[path = "supervisor_agent_validation.rs"]
mod agent_validation;
#[path = "supervisor_attachment.rs"]
mod attachment;
#[path = "supervisor_batch_v4.rs"]
mod batch_v4;
#[path = "supervisor_bootstrap_v4.rs"]
mod bootstrap_v4;
#[path = "supervisor_browser.rs"]
mod browser;
#[path = "supervisor_dormant_slot.rs"]
mod dormant_slot;
#[path = "supervisor_execute.rs"]
mod execute;
pub(crate) use execute::{mark_mutation_replayed, scope_mutation_replay, MutationObservation};
#[path = "supervisor_gate.rs"]
mod gate;
#[path = "supervisor_guards.rs"]
mod guards;
pub(crate) use guards::{mutation_fingerprint, MutationChecks, MutationExecutor};
#[cfg(test)]
#[path = "supervisor_prepared_status_tests.rs"]
mod prepared_status_tests;
#[path = "supervisor_recovery.rs"]
mod recovery;
#[path = "supervisor_startup.rs"]
mod startup;
#[path = "supervisor_status.rs"]
mod status;
#[path = "supervisor_workspace_effects.rs"]
mod workspace_effects;
#[path = "supervisor_workspace_reconciliation.rs"]
mod workspace_reconciliation;

pub(crate) use cma_runtime::decisions::Phase;

struct AgentProcess {
    launch: AgentLaunch,
    bridge: Arc<Bridge>,
    slot: Option<Arc<agent::slot_v4::SlotProcess>>,
    prepared_probe_fence: std::sync::atomic::AtomicU64,
}

impl AgentProcess {
    pub(super) fn observe_prepared_probe_fence(&self, fence: u64) -> bool {
        use std::sync::atomic::Ordering;
        let mut current = self.prepared_probe_fence.load(Ordering::Acquire);
        loop {
            if fence < current {
                return false;
            }
            if fence == current {
                return true;
            }
            match self.prepared_probe_fence.compare_exchange_weak(
                current,
                fence,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(observed) => current = observed,
            }
        }
    }
}

pub(crate) struct Supervisor {
    pub(crate) desktop_ownership: Arc<crate::desktop_ownership::DesktopReceiver>,
    pub(crate) manager_ownership: crate::manager_ownership::ManagerOwnership,
    config: RuntimeConfig,
    mutations: crate::mutation_store::Store,
    boot_id: String,
    phase: RwLock<Phase>,
    // Only a fresh runtime may prepare unowned work. Recovered homes require
    // renewed owner credentials even when their installation receipt survives.
    allow_unowned_preparation: bool,
    operation_gate: Arc<RwLock<()>>,
    slot_gates: std::sync::Mutex<HashMap<String, Arc<Mutex<()>>>>,
    worktree_gate: Arc<Mutex<()>>,
    spawn_slot_gate: Arc<Mutex<()>>,
    credential: CredentialHolder,
    agents: RwLock<BTreeMap<AgentSlot, AgentProcess>>,
    dormant_slots: RwLock<BTreeMap<AgentSlot, Arc<dormant_slot::DormantReopenSlot>>>,
    browsers: Mutex<BTreeMap<AgentSlot, crate::browser::Browser>>,
    resources: crate::resources::Sampler,
    writer_boundary: SupervisorBoundary,
    http: reqwest::Client,
    // Dropping the supervisor terminates the isolated desktop session.
    desktop_process: Option<crate::desktop_process::DesktopSession>,
}

impl Supervisor {
    pub(crate) async fn bootstrap_prepared_runtime_effect(
        &self,
        permit: &crate::mutation_ledger::MutationPermit,
        started: bool,
        request: BootstrapPreparedRuntimePayload,
    ) -> crate::mutation_ledger::Fenced<BootstrapPreparedRuntimeReceipt> {
        if !started {
            if *self.phase.read().await == Phase::Credentialed {
                return Err(RuntimeError::rejected(
                    "prepared_bootstrap_already_owned",
                    "prepared bootstrap requires a runtime without owner credentials",
                ));
            }
            if !self.allow_unowned_preparation {
                return Err(RuntimeError::rejected(
                    "prepared_bootstrap_requires_fresh_runtime",
                    "a recovered runtime requires an already admitted preparation",
                ));
            }
        }
        let ledger = self.mutations.mutation_ledger()?;
        if let Err(refusal) = ledger.publish_mutation(permit, || Ok(())).await? {
            return Ok(Err(refusal));
        }
        let installed = if started {
            // An unsettled ledger entry can outlive credential adoption and boot changes.
            // Recover the durable result without invoking the installer.
            let intent =
                crate::install::InstallIntent::from_plan(request.rt_op_id, request.install);
            self.replay_prepared_install(&intent)?
        } else {
            crate::install::run_bootstrap(&self.config, &request.rt_op_id, request.install).await?
        };
        if let Err(refusal) = ledger.publish_mutation(permit, || Ok(())).await? {
            return Ok(Err(refusal));
        }
        let mut phase = self.phase.write().await;
        if *phase == Phase::Provisioned {
            *phase = Phase::Installed;
        }
        Ok(Ok(BootstrapPreparedRuntimeReceipt {
            rt_op_id: installed.operation_id,
            install_request_sha256: installed.request_sha256,
            install_commands: installed.commands,
        }))
    }

    fn replay_prepared_install(
        &self,
        intent: &crate::install::InstallIntent,
    ) -> Result<crate::install::InstallCompletion> {
        use crate::install_state::InstallRecord;

        let Some(record) = crate::install_state::inspect(&self.config)? else {
            return Err(RuntimeError::unavailable(
                "prepared_bootstrap_proof_unavailable",
                "the started preparation has no published installation proof",
            ));
        };
        const INTENT_CONFLICT: &str =
            "ordinary installation does not match the admitted installation mode or request";
        if record
            .install_request()
            .is_some_and(|request| request != intent)
        {
            return Err(RuntimeError::rejected(
                "install_replay_mismatch",
                INTENT_CONFLICT,
            ));
        }
        match record {
            InstallRecord::Started { .. } => Err(RuntimeError::unavailable(
                "install_in_progress",
                "the admitted installation has not recorded an outcome yet",
            )),
            InstallRecord::Completed { receipt, .. } => Ok(receipt),
            InstallRecord::Failed {
                code,
                detail,
                retryable,
                ..
            } => Err(RuntimeError::recorded(code, detail, retryable)),
            InstallRecord::Indeterminate { .. } => Err(RuntimeError::rejected(
                "install_outcome_unknown",
                "a prior installation stopped without recording its outcome",
            )),
            InstallRecord::Inherited { .. } => Err(RuntimeError::rejected(
                "install_mode_conflict",
                INTENT_CONFLICT,
            )),
        }
    }

    pub(crate) fn stale_turn_seal_enabled(&self) -> bool {
        self.config
            .process_env
            .get(crate::bridge::STALE_TURN_SEAL_FLAG)
            .is_some_and(|value| value == "1")
    }

    pub(crate) async fn stale_turn_bridge(
        &self,
        target: &layer3_adapter::stale_turn::StaleTurnTarget,
    ) -> std::result::Result<Arc<Bridge>, cma_runtime_wire::stale_turn::StaleTurnHold> {
        use cma_runtime_wire::stale_turn::StaleTurnHold;
        if !self.stale_turn_seal_enabled() {
            return Err(StaleTurnHold::Unsupported);
        }
        if !target.is_valid()
            || target.sandbox_id != self.config.sandbox_id
            || target.runtime_boot != self.boot_id
            || target.runtime_generation != self.config.generation
        {
            return Err(StaleTurnHold::Unconfirmed);
        }
        self.require_credentialed()
            .await
            .map_err(|_| StaleTurnHold::Unconfirmed)?;
        self.bridge(&target.slot.0)
            .await
            .ok_or(StaleTurnHold::Unconfirmed)
    }
}

impl Supervisor {
    pub(crate) fn boot_id(&self) -> &str {
        &self.boot_id
    }

    pub(crate) fn has_retained_home(&self) -> bool {
        self.config.home_identity.is_some()
    }

    pub(crate) fn desktop_state(&self) -> Option<crate::desktop_process::DesktopState> {
        self.desktop_process
            .as_ref()
            .map(crate::desktop_process::DesktopSession::status)
    }

    pub(crate) fn desktop_generation(
        &self,
    ) -> Option<
        std::result::Result<
            crate::desktop_process::DesktopGeneration,
            crate::desktop_process::DesktopUnavailable,
        >,
    > {
        self.desktop_process
            .as_ref()
            .map(crate::desktop_process::DesktopSession::generation)
    }

    pub(crate) async fn shutdown_desktop(&self) {
        if let Some(desktop) = &self.desktop_process {
            desktop.shutdown().await;
        }
    }

    pub(crate) async fn dispatch(&self, request: RequestFrame) -> ResponseFrame {
        let operation = request.operation();
        if let Err(error) = self.mutations.verify() {
            return error.response(operation);
        }
        if let RequestFrame::BrowserControl(request) = request {
            return match self.browser_control(request).await {
                Ok(response) => response,
                Err(error) => error.response(operation),
            };
        }
        if let RequestFrame::Browser(request) = request {
            return match self.browser(request).await {
                Ok(response) => response,
                Err(error) => error.response(operation),
            };
        }
        // Observation must not repair journals or wait for archive capture/export.
        if let RequestFrame::ToolProxyStatus(request) = request {
            return match self.tool_proxy_status(request).await {
                Ok(status) => ResponseFrame::ToolProxyStatus(status),
                Err(error) => error.response(operation),
            };
        }
        if let RequestFrame::RuntimeStatus(request) = request {
            return match self.runtime_status(request).await {
                Ok(status) => ResponseFrame::RuntimeStatus(status),
                Err(error) => error.response(operation),
            };
        }
        if let RequestFrame::PreparedAgentStatus(request) = request {
            return match self.prepared_agent_status(request).await {
                Ok(status) => ResponseFrame::PreparedAgentStatus(status),
                Err(error) => error.response(operation),
            };
        }
        match self.execute_on_serving_home(request).await {
            Ok(response) => response,
            Err(error) => error.response(operation),
        }
    }

    // formal: blocked — Order async custody and proxy binding in the captured installation phase. | credential_phase_contract
    async fn install_credential(
        &self,
        operation: &str,
        credential: &cma_runtime_wire::wire::v4::CredentialPlan,
    ) -> Result<()> {
        use cma_runtime::decisions::{credential_plan, credential_request, CredentialStep};

        let route_requested = credential.github_route.is_some();
        let route_available = route_requested && self.supports_exact_github_credential_route();
        credential_request(operation.len(), route_requested, route_available)
            .map_err(credential_refusal)?;
        let phase = *self.phase.read().await;
        let mut proxies = None;
        for step in credential_plan(phase)
            .map_err(credential_refusal)?
            .into_iter()
            .flatten()
        {
            match step {
                CredentialStep::BindProxies => {
                    proxies = Some(PreparedProxies::bind(&self.config).await?);
                }
                CredentialStep::Deliver => self.credential.install(credential).await?,
                CredentialStep::StartProxies => {
                    proxies
                        .take()
                        .ok_or_else(|| {
                            RuntimeError::unavailable(
                                "credential_activation_invalid",
                                "credential activation requires bound proxies",
                            )
                        })?
                        .start(self.credential.clone());
                }
                CredentialStep::MarkCredentialed => {
                    *self.phase.write().await = Phase::Credentialed;
                }
            }
        }
        Ok(())
    }

    pub(crate) async fn bridge(&self, agent_id: &str) -> Option<Arc<Bridge>> {
        self.agents
            .read()
            .await
            .get(&AgentSlot::new(agent_id))
            .filter(|agent| {
                agent
                    .slot
                    .as_ref()
                    .is_none_or(|slot| slot.accepting_attachments())
            })
            .map(|agent| Arc::clone(&agent.bridge))
    }

    pub(crate) async fn export_history(&self, agent_id: &str) -> Result<Vec<u8>> {
        crate::history::export(&self.config, agent_id).await
    }

    pub(crate) async fn phase(&self) -> Phase {
        *self.phase.read().await
    }

    #[cfg(test)]
    pub(crate) async fn start_bridge_for_test(
        &self,
        launch: AgentLaunch,
    ) -> std::io::Result<Arc<Bridge>> {
        let bridge = Arc::new(Bridge::start(&launch, &self.config.process_env)?);
        self.agents.write().await.insert(
            launch.agent_id.clone(),
            AgentProcess {
                launch,
                bridge: Arc::clone(&bridge),
                slot: None,
                prepared_probe_fence: std::sync::atomic::AtomicU64::new(0),
            },
        );
        Ok(bridge)
    }

    #[cfg(test)]
    pub(crate) async fn install_credential_for_test(
        &self,
        operation: &str,
        credential: &cma_runtime_wire::wire::v4::CredentialPlan,
    ) -> Result<()> {
        self.install_credential(operation, credential).await
    }

    #[cfg(test)]
    pub(crate) async fn prepare_installation_for_test(
        &self,
        request: &crate::install::InstallIntent,
    ) -> Result<crate::install::InstallCompletion> {
        let _operation = self.operation_gate.write().await;
        self.recover_journals_locked().await?;
        let completed = crate::install::run(&self.config, request).await?;
        let mut phase = self.phase.write().await;
        if *phase == Phase::Provisioned {
            *phase = Phase::Installed;
        }
        Ok(completed)
    }
}

fn validate_environment(name: &str, value: &str) -> Result<()> {
    if name.is_empty()
        || name.contains('=')
        || name.contains('\0')
        || value.contains('\0')
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return Err(RuntimeError::rejected(
            "agent_environment_invalid",
            "agent environment contains an invalid name or value",
        ));
    }
    Ok(())
}

fn reserved(name: &str) -> bool {
    name == "HOME" || name == "PATH" || name.starts_with("CHRONO_") || name.starts_with("NYXID_")
}

#[cfg(test)]
#[path = "supervisor_authority_tests.rs"]
mod authority_tests;
#[cfg(test)]
#[path = "supervisor_filesystem_http_tests.rs"]
mod filesystem_http_tests;
#[cfg(test)]
#[path = "supervisor_indexed_tests.rs"]
mod indexed_tests;

#[cfg(test)]
#[path = "supervisor_mutation_tests.rs"]
mod mutation_tests;
#[cfg(test)]
#[path = "supervisor_persistent_home_tests.rs"]
mod persistent_home_tests;
#[cfg(test)]
#[path = "supervisor_restore_tests.rs"]
mod restore_tests;
#[cfg(test)]
#[path = "supervisor_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "supervisor_tool_proxy_tests.rs"]
mod tool_proxy_tests;

#[cfg(test)]
#[path = "supervisor_hot_rotation_tests.rs"]
mod hot_rotation_tests;

#[cfg(test)]
#[path = "supervisor_ledger_status_tests.rs"]
mod ledger_status_tests;

// formal: blocked — Map each credential refusal to its runtime error code and detail. | credential_request_contract
fn credential_refusal(refusal: cma_runtime::decisions::CredentialRefusal) -> RuntimeError {
    use cma_runtime::decisions::CredentialRefusal;

    let (code, detail) = match refusal {
        CredentialRefusal::InvalidOperation => (
            "credential_operation_invalid",
            "credential operation id is empty or too large",
        ),
        CredentialRefusal::GithubRouteUnavailable => (
            "credential_github_route_unavailable",
            "runtime does not have a GitHub credential proxy",
        ),
        CredentialRefusal::InstallationPending => (
            "install_not_completed",
            "credential cannot be installed before software installation completes",
        ),
    };
    RuntimeError::rejected(code, detail)
}
