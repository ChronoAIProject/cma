use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use layer3_adapter::wire::v4::{
    AgentProcessPlan, PreparedAgentResources, ReopenAgent, Reopened, RestartAgentPayload,
    RestartAgentReceipt, StopAgentPayload, StopAgentReceipt,
};
use layer3_adapter::{AgentLaunch, AgentSlot, ConversationId};
use tokio::time::Instant;

use super::receipts::{invalid_slot_record, SlotBinding};
use super::Supervisor;
use crate::bridge::{Bridge, StartupConversation};
use crate::failure::{Result, RuntimeError};
use crate::mutation_ledger::{Fenced, MutationPermit, MutationScope};
use crate::restart_spans;
use crate::supervisor::agent_resources::slot_workspace;
use crate::workspace_removal_paths::{self, Presence};
#[cfg(target_os = "linux")]
use crate::writer_process::slot_process_group::{SlotCgroup, SlotProcessGroup};

#[path = "supervisor_slot_open_notice.rs"]
mod open_notice;

const OPEN_TIMEOUT: Duration = Duration::from_secs(55);
const REOPEN_TIMEOUT: Duration = Duration::from_secs(40);
#[cfg(target_os = "linux")]
const REAP_TIMEOUT: Duration = Duration::from_millis(800);

pub(in crate::supervisor) struct SlotProcess {
    pub launch: AgentLaunch,
    pub bridge: Arc<Bridge>,
    confirmed: OnceLock<ConversationId>,
    opening: OnceLock<MutationPermit>,
    published_operation: Mutex<Option<String>>,
    sealed: AtomicBool,
    #[cfg(target_os = "linux")]
    custody: SlotCustody,
}

#[cfg(target_os = "linux")]
pub(in crate::supervisor) enum SlotCustody {
    Verified(SlotProcessGroup),
    Unconfirmed(Option<Arc<SlotCgroup>>),
}

impl SlotProcess {
    pub(in crate::supervisor) fn new(
        launch: AgentLaunch,
        bridge: Arc<Bridge>,
        #[cfg(target_os = "linux")] custody: SlotCustody,
    ) -> Self {
        Self {
            launch,
            bridge,
            confirmed: OnceLock::new(),
            opening: OnceLock::new(),
            published_operation: Mutex::new(None),
            sealed: AtomicBool::new(false),
            #[cfg(target_os = "linux")]
            custody,
        }
    }

    pub(in crate::supervisor) fn accepting_attachments(&self) -> bool {
        !self.sealed.load(Ordering::Acquire)
            && !self.bridge.is_ended()
            && self
                .published_operation
                .lock()
                .expect("slot publication lock poisoned")
                .is_some()
    }

    pub(in crate::supervisor) fn publish_operation(&self, operation: String) {
        *self
            .published_operation
            .lock()
            .expect("slot publication lock poisoned") = Some(operation);
    }

    pub(in crate::supervisor) fn attachment_launch_key(&self, operation: &str) -> Option<String> {
        let published = self
            .published_operation
            .lock()
            .expect("slot publication lock poisoned");
        if self.sealed.load(Ordering::Acquire)
            || self.bridge.is_ended()
            || published.as_deref() != Some(operation)
        {
            return None;
        }
        Some(self.launch.operation_id.clone())
    }

    pub(in crate::supervisor) fn confirms_conversation(
        &self,
        conversation: &ConversationId,
    ) -> bool {
        self.confirmed.get() == Some(conversation)
    }

    pub(in crate::supervisor) fn verified_writer_identity(&self) -> Option<(i32, u64)> {
        #[cfg(target_os = "linux")]
        if let SlotCustody::Verified(group) = &self.custody {
            return Some(group.identity());
        }
        None
    }

    pub async fn confirm(&self, expected: Option<&ConversationId>) -> Result<ConversationId> {
        if let Some(confirmed) = self.confirmed.get() {
            if expected.is_some_and(|expected| expected != confirmed)
                || self.sealed.load(Ordering::Acquire)
                || self.bridge.is_ended()
            {
                return Err(invalid_slot_record());
            }
            return Ok(confirmed.clone());
        }
        #[cfg(target_os = "linux")]
        if matches!(&self.custody, SlotCustody::Unconfirmed(_)) {
            return Err(finality(
                "slot leader custody could not be established at spawn",
            ));
        }
        let (conversation, budget) = match expected {
            Some(id) => (StartupConversation::Load(id), REOPEN_TIMEOUT),
            None => (StartupConversation::New, OPEN_TIMEOUT),
        };
        let confirmed = self
            .bridge
            .verify_startup(&self.launch.cwd, conversation, Instant::now() + budget)
            .await
            .map_err(|error| RuntimeError::rejected("agent_startup_failed", error.to_string()))?;
        self.confirmed
            .set(confirmed.clone())
            .map_err(|_| invalid_slot_record())?;
        Ok(confirmed)
    }

    #[cfg(target_os = "linux")]
    pub async fn quiesce(&self, siblings: &[(i32, u64)]) -> Result<()> {
        self.sealed.store(true, Ordering::Release);
        self.bridge.seal_slot_ingress().await;
        match &self.custody {
            SlotCustody::Verified(group) => group.quiesce(siblings).await.map_err(finality)?,
            SlotCustody::Unconfirmed(Some(cgroup)) => {
                cgroup.kill_and_wait_empty().await.map_err(finality)?
            }
            // The numeric PID has no spawn-time identity. Only the original
            // child reaper and an independent namespace scan can clear it.
            SlotCustody::Unconfirmed(None) => {}
        }
        tokio::time::timeout(REAP_TIMEOUT, self.bridge.wait_reaped())
            .await
            .map_err(|_| finality("slot leader was not reaped before the deadline"))?
            .map_err(finality)?;
        if matches!(&self.custody, SlotCustody::Unconfirmed(None)) {
            crate::writer_process::verify_slot_namespace_absence(siblings)
                .await
                .map_err(finality)?;
        }
        Ok(())
    }

    #[cfg(not(target_os = "linux"))]
    pub async fn quiesce(&self, _siblings: &[(i32, u64)]) -> Result<()> {
        Err(finality(
            "strict slot finality requires Linux process evidence",
        ))
    }
}

impl Supervisor {
    pub(crate) async fn stop_agent_effect(
        &self,
        permit: &MutationPermit,
        _started: bool,
        request: StopAgentPayload,
    ) -> Fenced<StopAgentReceipt> {
        if matches!(
            permit.scope(),
            MutationScope::Sandbox | MutationScope::Credential
        ) {
            return Err(invalid_slot_record());
        }
        if let Err(refusal) = self.check_slot_publication(permit).await? {
            return Ok(Err(refusal));
        }
        if let Err(refusal) = self.stop_owned_slot(permit, &request.slot).await? {
            return Ok(Err(refusal));
        }
        tracing::info!(
            event = "agent_slot_operation",
            action = "stop",
            boot = self.boot_id,
            slot = request.slot.as_str(),
            rt_op_id = request.rt_op_id,
            live_processes = 0,
        );
        Ok(Ok(StopAgentReceipt {
            rt_op_id: request.rt_op_id,
            slot: request.slot,
            live_processes: 0,
        }))
    }

    pub(crate) async fn restart_agent_effect(
        &self,
        permit: &MutationPermit,
        started: bool,
        request: RestartAgentPayload,
    ) -> Fenced<RestartAgentReceipt> {
        restart_spans::record_ledger_decision(started);
        let rt_op_id = request.rt_op_id;
        let reopened = match self.reopen_slot(permit, &rt_op_id, request.agent).await? {
            Ok(reopened) => reopened,
            Err(refusal) => return Ok(Err(refusal)),
        };
        Ok(Ok(RestartAgentReceipt { rt_op_id, reopened }))
    }

    pub(crate) async fn reopen_slot(
        &self,
        permit: &MutationPermit,
        operation: &str,
        plan: ReopenAgent,
    ) -> Fenced<Reopened> {
        let agent = plan.agent_id.clone();
        let slot = agent.as_str().to_owned();
        let body = async move {
            let verify_started = std::time::Instant::now();
            if let Err(refusal) = self.check_slot_publication(permit).await? {
                return Ok(Err(refusal));
            }
            let binding =
                SlotBinding::read(&self.config, &agent)?.ok_or_else(invalid_slot_record)?;
            if !matches!(permit.scope(), MutationScope::Sandbox) {
                binding.require_workspace(slot_workspace(permit, &agent)?)?;
            }
            let resources = binding.resources.as_ref().ok_or_else(invalid_slot_record)?;
            if resources.worktree_path != plan.cwd
                || resources.home != plan.home
                || binding.conversation.as_ref() != Some(&plan.conversation_id)
                || binding.home_adoption.is_some()
                || workspace_removal_paths::inspect_live(
                    &self.config.home,
                    &binding.workspace,
                    &binding.worktree.workspace,
                )? != Presence::Original
            {
                return Err(invalid_slot_record());
            }
            binding
                .home_identity
                .ok_or_else(invalid_slot_record)?
                .require(Path::new(&plan.home))?;
            binding
                .worktree_identity
                .ok_or_else(invalid_slot_record)?
                .require(Path::new(&plan.cwd))?;
            crate::conversation::verify_named(Path::new(&plan.home), &plan.conversation_id.0)?;
            restart_spans::phase("reopen_binding_verify", verify_started, true);
            let conversation = match self
                .confirm_slot_process(
                    permit,
                    operation,
                    resources,
                    plan.launch,
                    Some(&plan.conversation_id),
                )
                .await?
            {
                Ok(conversation) => conversation,
                Err(refusal) => return Ok(Err(refusal)),
            };
            Ok(Ok(Reopened {
                agent_id: agent,
                conversation_id: conversation,
            }))
        };
        restart_spans::scope_reopen(self, permit, operation, &slot, body).await
    }

    pub(crate) async fn stop_owned_slot(
        &self,
        permit: &MutationPermit,
        slot: &AgentSlot,
    ) -> Fenced<()> {
        crate::paths::safe_component(slot.as_str(), "agent slot")?;
        let workspace = match permit.scope() {
            MutationScope::Sandbox => None,
            MutationScope::Workspace { workspace } => Some(workspace.as_str()),
            MutationScope::AgentSlot { .. } => Some(slot_workspace(permit, slot)?),
            MutationScope::Credential => return Err(invalid_slot_record()),
        };
        let mut binding = SlotBinding::read(&self.config, slot)?;
        if let Some(binding) = &binding {
            if let Some(workspace) = workspace {
                binding.require_workspace(workspace)?;
            }
        } else if self
            .mutations
            .active(crate::mutation_store::ProcessFilter::Agent(
                slot.as_str().into(),
            ))
            .await?
        {
            return Err(finality(
                "historical slot writer has no verified v4 custody",
            ));
        }
        if let Err(refusal) = self.check_slot_publication(permit).await? {
            return Ok(Err(refusal));
        }
        let _gates = restart_spans::stop_gates(&self.worktree_gate, &self.spawn_slot_gate).await;
        let process = {
            let active = self.agents.read().await;
            match active.get(slot) {
                Some(process) => Some(
                    process
                        .slot
                        .clone()
                        .ok_or_else(|| finality("live bridge has no verified v4 slot custody"))?,
                ),
                None => None,
            }
        };
        let writer = binding.as_ref().and_then(|binding| binding.writer.as_ref());
        if let Some(process) = process {
            if writer.is_none_or(|writer| {
                writer.boot != self.boot_id || writer.operation != process.launch.operation_id
            }) {
                return Err(finality(
                    "live bridge disagrees with the recorded slot writer",
                ));
            }
            let siblings = self
                .agents
                .read()
                .await
                .values()
                .filter_map(|entry| {
                    let sibling = entry.slot.as_ref()?;
                    if Arc::ptr_eq(&process, sibling) {
                        return None;
                    }
                    sibling.verified_writer_identity()
                })
                .collect::<Vec<_>>();
            #[cfg(target_os = "linux")]
            let siblings = {
                let mut siblings = siblings;
                siblings.extend(
                    self.desktop_process
                        .as_ref()
                        .and_then(|desktop| desktop.live_process_identity()),
                );
                siblings
            };
            process.quiesce(&siblings).await?;
            if let Some(binding) = binding.take() {
                if let Err(refusal) = self.clear_slot_writer(permit, binding).await? {
                    return Ok(Err(refusal));
                }
            }
            let mut active = self.agents.write().await;
            if !active
                .get(slot)
                .and_then(|candidate| candidate.slot.as_ref())
                .is_some_and(|current| Arc::ptr_eq(&process, current))
            {
                return Err(finality("slot custody changed while joining the process"));
            }
            active.remove(slot);
            drop(active);
            self.browsers.lock().await.remove(slot);
        } else if let Some(writer) = writer {
            self.require_prior_writer_absence(&writer.boot)?;
            if let Some(binding) = binding {
                if let Err(refusal) = self.clear_slot_writer(permit, binding).await? {
                    return Ok(Err(refusal));
                }
            }
        }
        Ok(Ok(()))
    }

    pub(in crate::supervisor) fn require_prior_writer_absence(&self, boot: &str) -> Result<()> {
        let started = std::time::Instant::now();
        let result = if boot == self.boot_id {
            Err(finality("known slot writer has no in-memory custody"))
        } else {
            self.writer_boundary.require_no_writers().map_err(finality)
        };
        restart_spans::phase("prior_writer_proof", started, result.is_ok());
        result
    }

    pub(in crate::supervisor) async fn check_slot_publication(
        &self,
        permit: &MutationPermit,
    ) -> Fenced<()> {
        self.mutations
            .mutation_ledger()?
            .publish_mutation(permit, || Ok(()))
            .await
    }

    pub(in crate::supervisor) async fn confirm_slot_process(
        &self,
        permit: &MutationPermit,
        operation: &str,
        resources: &PreparedAgentResources,
        plan: AgentProcessPlan,
        conversation: Option<&ConversationId>,
    ) -> Fenced<ConversationId> {
        let prior = self
            .agents
            .read()
            .await
            .get(&resources.agent_id)
            .and_then(|process| process.slot.clone());
        let process = if let Some(prior) = prior {
            if prior.launch.operation_id != operation {
                return Err(invalid_slot_record());
            }
            prior
        } else {
            let spawn = self.spawn_and_register_slot_process(permit, operation, resources, plan);
            match restart_spans::timed_fenced("reopen_spawn_register", spawn).await? {
                Ok(process) => process,
                Err(refusal) => return Ok(Err(refusal)),
            }
        };
        if conversation.is_none() {
            let _ = process.opening.set(permit.clone());
        }
        let confirmed =
            match restart_spans::timed_result("reopen_acp_confirm", process.confirm(conversation))
                .await
            {
                Ok(confirmed) => confirmed,
                Err(error) => {
                    if let Err(refusal) = self.stop_owned_slot(permit, &resources.agent_id).await? {
                        return Ok(Err(refusal));
                    }
                    return Err(error);
                }
            };
        let config = self.config.clone();
        let publish = self
            .mutations
            .mutation_ledger()?
            .publish_mutation(permit, move || {
                let mut binding = SlotBinding::read(&config, &process.launch.agent_id)?
                    .ok_or_else(invalid_slot_record)?;
                if binding
                    .writer
                    .as_ref()
                    .is_none_or(|writer| writer.operation != process.launch.operation_id)
                    || process.sealed.load(Ordering::Acquire)
                {
                    return Err(invalid_slot_record());
                }
                binding.conversation = Some(confirmed.clone());
                binding.write(&config)?;
                process.publish_operation(process.launch.operation_id.clone());
                Ok(confirmed)
            });
        restart_spans::timed_fenced("reopen_binding_publish", publish).await
    }

    pub(crate) async fn slot_attachment_launch_key(
        &self,
        slot: &AgentSlot,
        operation: &str,
    ) -> Option<String> {
        self.agents
            .read()
            .await
            .get(slot)?
            .slot
            .as_ref()?
            .attachment_launch_key(operation)
    }
}

pub(in crate::supervisor) fn finality(error: impl ToString) -> RuntimeError {
    RuntimeError::unavailable("agent_process_finality_unconfirmed", error.to_string())
}
