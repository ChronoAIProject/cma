use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use layer3_adapter::wire::v4::{AgentProcessPlan, PreparedAgentResources, ReopenAgent, Reopened};
use layer3_adapter::{AgentLaunch, AgentSlot, ConversationId};
use tokio::time::Instant;

use super::receipts::{invalid_slot_record, SlotBinding};
use super::Supervisor;
use crate::bridge::{Bridge, StartupConversation};
use crate::failure::{Result, RuntimeError};
use crate::mutation_ledger::{Fenced, MutationPermit, MutationScope};
use crate::supervisor::{agent_process::SlotSpawnMode, agent_resources::slot_workspace};
use crate::workspace_removal_paths::{self, Presence};
#[cfg(target_os = "linux")]
use crate::writer_process::slot_process_group::{SlotCgroup, SlotProcessGroup};

#[path = "supervisor_slot_open_notice.rs"]
mod open_notice;

pub(in crate::supervisor) const OPEN_TIMEOUT: Duration = Duration::from_secs(55);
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

    #[cfg(target_os = "linux")]
    fn uses_cgroup_containment(&self) -> bool {
        match &self.custody {
            SlotCustody::Verified(group) => group.has_cgroup(),
            SlotCustody::Unconfirmed(cgroup) => cgroup.is_some(),
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn uses_cgroup_containment(&self) -> bool {
        false
    }

    pub(in crate::supervisor) fn set_opening(&self, permit: &MutationPermit) {
        let _ = self.opening.set(permit.clone());
    }

    pub(in crate::supervisor) async fn verify_initialize(
        &self,
        deadline: Instant,
    ) -> Result<serde_json::Value> {
        #[cfg(target_os = "linux")]
        if matches!(&self.custody, SlotCustody::Unconfirmed(_)) {
            return Err(finality(
                "slot leader custody could not be established at spawn",
            ));
        }
        self.bridge
            .verify_initialize(deadline)
            .await
            .map_err(|error| RuntimeError::rejected("agent_startup_failed", error.to_string()))
    }

    pub(in crate::supervisor) async fn confirm_session(
        &self,
        conversation: StartupConversation<'_>,
        initialized: &serde_json::Value,
        deadline: Instant,
    ) -> Result<ConversationId> {
        let confirmed = self
            .bridge
            .verify_session(&self.launch.cwd, conversation, initialized, deadline)
            .await
            .map_err(|error| RuntimeError::rejected("agent_startup_failed", error.to_string()))?;
        self.confirmed
            .set(confirmed.clone())
            .map_err(|_| invalid_slot_record())?;
        Ok(confirmed)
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
        let (conversation, budget) = match expected {
            Some(id) => (StartupConversation::Load(id), REOPEN_TIMEOUT),
            None => (StartupConversation::New, OPEN_TIMEOUT),
        };
        let deadline = Instant::now() + budget;
        let initialized = self.verify_initialize(deadline).await?;
        self.confirm_session(conversation, &initialized, deadline)
            .await
    }

    #[cfg(target_os = "linux")]
    pub async fn quiesce(&self, siblings: &[(i32, u64)]) -> Result<()> {
        self.sealed.store(true, Ordering::Release);
        let (home, id) = (&self.launch.home, self.confirmed.get());
        crate::conversation::wait_before_quiesce(&self.bridge, home, id).await;
        self.bridge.seal_slot_ingress().await;
        match &self.custody {
            SlotCustody::Verified(group) => group.quiesce(siblings).await.map_err(finality)?,
            SlotCustody::Unconfirmed(Some(cgroup)) => {
                cgroup.kill_and_wait_empty().await.map_err(finality)?
            }
            // Numeric PID lacks spawn-time identity; reaper and namespace scan clear it.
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
    pub(crate) async fn reopen_slot(
        &self,
        permit: &MutationPermit,
        operation: &str,
        plan: ReopenAgent,
        spawn_mode: SlotSpawnMode,
    ) -> Fenced<Reopened> {
        let started = Instant::now();
        let agent = plan.agent_id.clone();
        let binding = SlotBinding::read(&self.config, &agent)?.ok_or_else(invalid_slot_record)?;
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
        let (home_id, worktree_id) = (
            binding.home_identity.ok_or_else(invalid_slot_record)?,
            binding.worktree_identity.ok_or_else(invalid_slot_record)?,
        );
        home_id.require(Path::new(&plan.home))?;
        worktree_id.require(Path::new(&plan.cwd))?;
        crate::conversation::verify_named(Path::new(&plan.home), &plan.conversation_id.0)?;
        let prepare_ms = elapsed_ms(started);
        let (conversation_id, spawn_ms, verify_startup_ms) = match self
            .confirm_slot_process(
                permit,
                operation,
                resources,
                plan.launch,
                Some(&plan.conversation_id),
                spawn_mode,
            )
            .await?
        {
            Ok(confirmed) => confirmed,
            Err(refusal) => return Ok(Err(refusal)),
        };
        tracing::info!(
            event = "agent_slot_operation",
            action = "reopen",
            boot = self.boot_id,
            slot = agent.as_str(),
            rt_op_id = operation,
            prepare_ms,
            spawn_ms,
            verify_startup_ms,
            total_ms = elapsed_ms(started),
        );
        Ok(Ok(Reopened {
            agent_id: agent,
            conversation_id,
        }))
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
        let process = self.agents.read().await.get(slot).map(|entry| {
            entry
                .slot
                .clone()
                .ok_or_else(|| finality("live bridge has no verified v4 slot custody"))
        });
        let process = process.transpose()?;
        let writer = binding.as_ref().and_then(|binding| binding.writer.as_ref());
        if let Some(process) = process {
            if writer.is_none_or(|writer| {
                writer.boot != self.boot_id || writer.operation != process.launch.operation_id
            }) {
                return Err(finality(
                    "live bridge disagrees with the recorded slot writer",
                ));
            }
            // Hold worktree_gate -> spawn_slot_gate only for fallback /proc scans;
            // delegated cgroups quiesce their own subtree directly.
            let (_worktree, _spawn, siblings) = if process.uses_cgroup_containment() {
                (None, None, Vec::new())
            } else {
                let worktree = self.worktree_gate.lock().await;
                let spawn = self.spawn_slot_gate.lock().await;
                let mut siblings = Vec::new();
                siblings.extend(self.agents.read().await.values().filter_map(|entry| {
                    let sibling = entry.slot.as_ref()?;
                    (!Arc::ptr_eq(&process, sibling))
                        .then_some(sibling)?
                        .verified_writer_identity()
                }));
                #[cfg(target_os = "linux")]
                siblings.extend(
                    self.desktop_process
                        .as_ref()
                        .and_then(|desktop| desktop.live_process_identity()),
                );
                (Some(worktree), Some(spawn), siblings)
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
            let _worktree = self.worktree_gate.lock().await;
            let _spawn = self.spawn_slot_gate.lock().await;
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
        if boot == self.boot_id {
            return Err(finality("known slot writer has no in-memory custody"));
        }
        self.writer_boundary.require_no_writers().map_err(finality)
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
        spawn_mode: SlotSpawnMode,
    ) -> Fenced<(ConversationId, u64, u64)> {
        let prior = self
            .agents
            .read()
            .await
            .get(&resources.agent_id)
            .and_then(|process| process.slot.clone());
        let spawn_started = Instant::now();
        let (process, spawn_ms) = match prior {
            Some(prior)
                if prior.launch.operation_id == operation
                    && !matches!(spawn_mode, SlotSpawnMode::FreshHome(_)) =>
            {
                (prior, 0)
            }
            Some(_) => return Err(invalid_slot_record()),
            None => match self
                .spawn_and_register_slot_process(permit, operation, resources, plan, spawn_mode)
                .await?
            {
                Ok(process) => (process, elapsed_ms(spawn_started)),
                Err(refusal) => return Ok(Err(refusal)),
            },
        };
        if conversation.is_none() {
            let _ = process.opening.set(permit.clone());
        }
        let verify_started = Instant::now();
        let confirmed = match process.confirm(conversation).await {
            Ok(confirmed) => confirmed,
            Err(error) => {
                if let Err(refusal) = self.stop_owned_slot(permit, &resources.agent_id).await? {
                    return Ok(Err(refusal));
                }
                return Err(error);
            }
        };
        let verify_ms = elapsed_ms(verify_started);
        self.publish_confirmed_conversation(permit, process, confirmed, spawn_ms, verify_ms)
            .await
    }

    pub(in crate::supervisor) async fn publish_confirmed_conversation(
        &self,
        permit: &MutationPermit,
        process: Arc<SlotProcess>,
        confirmed: ConversationId,
        spawn_ms: u64,
        verify_ms: u64,
    ) -> Fenced<(ConversationId, u64, u64)> {
        let config = self.config.clone();
        self.mutations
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
                if binding.conversation.as_ref() != Some(&confirmed) {
                    binding.conversation = Some(confirmed.clone());
                    binding.write(&config)?;
                }
                process.publish_operation(process.launch.operation_id.clone());
                Ok((confirmed, spawn_ms, verify_ms))
            })
            .await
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

fn elapsed_ms(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

pub(in crate::supervisor) fn finality(error: impl ToString) -> RuntimeError {
    RuntimeError::unavailable("agent_process_finality_unconfirmed", error.to_string())
}
