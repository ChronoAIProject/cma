use std::time::Duration;

use layer2_core::operation_keys::DeterministicKeyTree;
use layer3_adapter::codex::{render_open_agent_plan, CodexConfig};
use layer3_adapter::wire::v4::{
    MutationProvenance, OpenAgentCompleteRequest, OpenAgentCompleteResponse,
    PreparedAgentResources, ReadOpenAgentNoticePayload, ReadOpenAgentNoticeRequest,
    RuntimeIdentity,
};
use layer3_adapter::{AdapterError, AgentHomeRequest, RuntimeHandle};

use super::{
    ActiveOpLease, AgentId, AgentOpenError, AgentOperationClaim, AgentStartupReady, AgentWorker,
    Confirmed, OpExecPhase, PhaseBError, QuiescenceTarget, SandboxStoreError, VerifiedAgentOpen,
};
use crate::sandbox::agent_worker::support::lifecycle_failure::StartupAttemptPersistence;
use crate::sandbox::agent_worker::{
    inspection_park, ledger_telemetry, startup_timing::StartupTiming, support::adapter_failure,
};
use crate::sandbox::runtime_attachment::{
    direct_open_runtime, needs_fresh_open_inspection, open_agent_once,
};
use crate::store::startup_open::{StartupSkillFailure, StartupWorktreeRefusal, INVALID_SKILL_PIN};
use layer2_core::sandbox::AgentEffect;

impl From<PhaseBError> for AgentOpenError {
    fn from(error: PhaseBError) -> Self {
        Self::Effect(error)
    }
}
impl From<SandboxStoreError> for AgentOpenError {
    fn from(error: SandboxStoreError) -> Self {
        match error {
            SandboxStoreError::Unavailable(_)
            | SandboxStoreError::Conflict
            | SandboxStoreError::TransactionCleanupCapacityExhausted => {
                PhaseBError::RetryAfter(Duration::from_millis(250)).into()
            }
            _ => PhaseBError::Fatal.into(),
        }
    }
}
impl From<AdapterError> for AgentOpenError {
    fn from(error: AdapterError) -> Self {
        match error {
            AdapterError::StaleFence { .. } => Self::StaleFence,
            AdapterError::AccessRevoked => Self::Superseded,
            error @ AdapterError::RuntimeStartupHold(_) => {
                ledger_telemetry::observe(&adapter_failure(error));
                Self::StartupHold
            }
            error @ AdapterError::RuntimeLedgerHold(_) => {
                ledger_telemetry::observe(&adapter_failure(error));
                PhaseBError::RetryAfter(Duration::from_millis(250)).into()
            }
            AdapterError::Unavailable(_)
            | AdapterError::RuntimeCapacity(_)
            | AdapterError::AtCapacity(_)
            | AdapterError::TransactionCleanupCapacityExhausted => {
                PhaseBError::RetryAfter(Duration::from_millis(250)).into()
            }
            _ => PhaseBError::Fatal.into(),
        }
    }
}

impl AgentOperationClaim {
    pub(super) async fn open(
        &self,
        worker: &AgentWorker,
        config: &CodexConfig,
        persistence: &dyn StartupAttemptPersistence,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<VerifiedAgentOpen, AgentOpenError> {
        let QuiescenceTarget::AgentSlot {
            slot,
            authority_fence,
            boot_id,
            ..
        } = &self.context.quiescence_target
        else {
            return Err(PhaseBError::Fatal.into());
        };
        let Some(material) = persistence.open_material().await? else {
            return Err(AgentOpenError::StaleFence);
        };
        if !scope_is_current() {
            return Err(AgentOpenError::Superseded);
        }
        let key = self
            .context
            .keys()
            .supervisor_operation_key("open_agent_complete");
        let expected = self
            .expected_open_resources(key.as_str())
            .ok_or(PhaseBError::Fatal)?;
        let provenance = MutationProvenance {
            originating_fence: material.originating_fence,
            runtime: RuntimeIdentity {
                sandbox_id: self.context.sandbox_id.to_string(),
                generation: self.context.runtime_generation,
                home_identity: self.home_identity.clone(),
                boot_id: boot_id.clone(),
            },
            workspace_id: Some(self.workspace_id.to_string()),
        };
        if !self.matches_provenance(&provenance, *authority_fence) {
            return Err(PhaseBError::Fatal.into());
        }
        let startup = self.startup.as_deref().ok_or(AgentOpenError::Superseded)?;
        let work = &startup.agent.work;
        if work.resolved_skills.is_none()
            && (work
                .receipts
                .iter()
                .any(|receipt| receipt.effect == AgentEffect::MaterializeHome)
                || work
                    .cleanup_debt
                    .iter()
                    .any(|debt| debt.effect == AgentEffect::MaterializeHome))
        {
            return Err(AgentOpenError::Skill(StartupSkillFailure::Missing));
        }
        let mut timing = StartupTiming::new(&startup.agent);
        let conversation_generation = startup
            .agent
            .conversation
            .runtime_generation
            .unwrap_or_default()
            .checked_add(1)
            .ok_or(PhaseBError::Fatal)?;
        let options = crate::sandbox::runtime_mapping::runtime_options(
            &startup.agent,
            &startup.sandbox,
            &startup.worktree,
        );
        let (payload, resolved_skills) = match material.payload {
            Some(payload) => {
                use crate::sandbox::agent_worker::support::mapping::valid_runtime_skill_locator;
                if !payload
                    .resources
                    .skills
                    .iter()
                    .all(|skill| valid_runtime_skill_locator(&skill.source_url))
                {
                    return Err(AgentOpenError::Skill(StartupSkillFailure::Invalid));
                }
                (payload, None)
            }
            None => {
                use crate::sandbox::agent_skills::AgentSkillResolutionError;
                let resolver = &worker.dependencies.skills;
                let resolve_error = |error| match error {
                    AgentSkillResolutionError::Unavailable(_) => {
                        PhaseBError::RetryAfter(Duration::from_millis(250)).into()
                    }
                    AgentSkillResolutionError::NotFound(_) => {
                        AgentOpenError::Skill(StartupSkillFailure::NotFound)
                    }
                    AgentSkillResolutionError::Invalid(_) => {
                        AgentOpenError::Skill(StartupSkillFailure::Invalid)
                    }
                };
                let resolved = match &startup.agent.work.resolved_skills {
                    Some(material) => material.clone(),
                    None => resolver
                        .resolve(&startup.sandbox, &startup.agent.profile.content.skills)
                        .await
                        .map_err(resolve_error)?,
                };
                crate::sandbox::validate_skill_selection(
                    &startup.agent.profile.content.skills,
                    &resolved,
                )
                .map_err(resolve_error)?;
                let skills = resolver.runtime_skills(&resolved).map_err(resolve_error)?;
                crate::sandbox::agent_worker::support::mapping::validate_runtime_skills(
                    &resolved, &skills,
                )
                .map_err(|_| AgentOpenError::Skill(StartupSkillFailure::Invalid))?;
                let home = AgentHomeRequest::new(
                    key.as_str(),
                    options.clone(),
                    &startup.agent.profile.content.system_prompt,
                    skills,
                );
                let payload = render_open_agent_plan(
                    &home,
                    self.worktree.clone(),
                    expected.base_commit.clone(),
                    config,
                )?;
                (payload, Some(resolved))
            }
        };
        if payload.rt_op_id != key.as_str()
            || payload.resources.agent_id.as_str() != slot
            || payload.resources.worktree != self.worktree
            || payload.resources.base != expected.base_commit
        {
            return Err(PhaseBError::Fatal.into());
        }
        match persistence
            .pin_open_payload(
                &self.context,
                &payload,
                &provenance,
                resolved_skills.as_deref(),
            )
            .await
            .map_err(|error| match error {
                SandboxStoreError::InvalidTransaction(INVALID_SKILL_PIN) => {
                    AgentOpenError::Skill(StartupSkillFailure::Invalid)
                }
                SandboxStoreError::Conflict => error.into(),
                // Unknown publication requires durable readback before this
                // claim may retry or start rollback.
                error => AgentOpenError::Write(error),
            })? {
            Confirmed::Applied(()) | Confirmed::Replayed(()) => {}
            Confirmed::StaleFence => return Err(AgentOpenError::StaleFence),
            Confirmed::Superseded => return Err(AgentOpenError::Superseded),
        }
        timing.completed("open_intent");
        let open_request_sha256 =
            layer2_core::profiles::content_digest(&payload).map_err(|_| PhaseBError::Fatal)?;
        let request = OpenAgentCompleteRequest::new_v4(*authority_fence, payload, provenance);
        let open_permits = worker.acquire_open_permits(&self.context.sandbox_id).await;
        if !scope_is_current() {
            return Err(AgentOpenError::Superseded);
        }
        let adapter = worker.dependencies.adapter.as_ref();
        let own_credentials = startup.sandbox.profile.content.model_access
            == layer2_core::profiles::ModelAccess::OwnCredentials;
        let takeover = self.context.lease.op_fence > self.context.lease.originating_fence();
        let mut direct_reply = None;
        if !own_credentials && self.context.lease.phase == OpExecPhase::Executing {
            let store = worker.dependencies.store.as_ref();
            if let Some(runtime) = direct_open_runtime(
                adapter,
                &worker.config.deployment_id,
                store,
                &startup.sandbox,
                (
                    self.context.runtime_generation,
                    boot_id,
                    &self.home_identity,
                ),
                takeover,
            )
            .await
            {
                let ok = !takeover
                    || worker
                        .confirm_inspection(&startup.agent, &startup.sandbox, &self.context.lease)
                        .await
                        .is_ok();
                if ok {
                    timing.completed("open_context");
                    let started = tokio::time::Instant::now();
                    let reply = open_agent_once(adapter, &runtime, &request, options.clone()).await;
                    if !needs_fresh_open_inspection(&reply) {
                        worker.observe_runtime_startup(&startup.sandbox, started, &reply);
                        direct_reply = Some(reply);
                    }
                }
            }
        }
        let reply = if let Some(reply) = direct_reply {
            reply
        } else {
            if !scope_is_current() {
                return Err(AgentOpenError::Superseded);
            }
            let runtime = self
                .inspect_claimed_runtime(worker, &self.context.lease)
                .await?;
            timing.completed("open_context");
            if !scope_is_current() {
                return Err(AgentOpenError::Superseded);
            }
            let opening = open_agent_once(adapter, &runtime, &request, options);
            if own_credentials {
                let notice = ReadOpenAgentNoticeRequest::new_v4(
                    *authority_fence,
                    ReadOpenAgentNoticePayload {
                        rt_op_id: request.request.rt_op_id.clone(),
                        slot: request.request.resources.agent_id.clone(),
                    },
                    request.provenance.clone().ok_or(PhaseBError::Fatal)?,
                );
                let read_notice = async {
                    let mut checks = tokio::time::interval(Duration::from_millis(250));
                    checks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                    loop {
                        checks.tick().await;
                        if !scope_is_current() {
                            return AgentOpenError::Superseded;
                        }
                        let reply = match adapter.read_open_agent_notice(&runtime, &notice).await {
                            Ok(reply) => reply,
                            Err(AdapterError::Unavailable(_)) => continue,
                            Err(error) => return error.into(),
                        };
                        if reply.authority_fence != *authority_fence
                            || reply.receipt.rt_op_id != notice.request.rt_op_id
                        {
                            return AgentOpenError::Effect(PhaseBError::Fatal);
                        }
                        let Some(challenge) = reply.receipt.notice else {
                            continue;
                        };
                        match persistence
                            .publish_open_notice(&self.context, challenge)
                            .await
                        {
                            Ok(Confirmed::Applied(()) | Confirmed::Replayed(())) => {
                                return std::future::pending().await;
                            }
                            Ok(Confirmed::Superseded) => return AgentOpenError::Superseded,
                            Ok(Confirmed::StaleFence) => return AgentOpenError::StaleFence,
                            Err(
                                SandboxStoreError::Conflict | SandboxStoreError::Unavailable(_),
                            ) => {}
                            Err(error) => return AgentOpenError::Write(error),
                        }
                    }
                };
                tokio::select! {
                    biased;
                    reply = opening => reply,
                    error = read_notice => return Err(error),
                }
            } else {
                opening.await
            }
        };
        let reply = reply.map_err(|error| {
            // Only the Open receiver can attest that checkout ended before Home or launch.
            if let AdapterError::Rejected(message) = &error {
                if let Some(detail) = message.strip_prefix("agent_worktree_checkout_retained: ") {
                    return AgentOpenError::Worktree(StartupWorktreeRefusal {
                        effect_key: key.to_string(),
                        request_sha256: open_request_sha256.clone(),
                        detail: detail.to_owned(),
                        observed_on_purge: false,
                    });
                }
            }
            error.into()
        })?;
        drop(open_permits);
        timing.completed("open_runtime");
        let verified = self.verify_open_reply(
            reply,
            &expected,
            conversation_generation,
            &open_request_sha256,
        )?;
        if !scope_is_current() {
            return Err(AgentOpenError::Superseded);
        }
        // Desktop preparation happens inside the same custody and timeout
        // boundary as Open, before Ready can release the original command.
        layer2_core::sandbox::desktop_creation::prepare_desktop(
            worker.dependencies.adapter.as_ref(),
            &startup.agent,
            &startup.sandbox,
        )
        .await
        .map_err(|detail| {
            tracing::warn!(
                agent_id = %startup.agent.id,
                detail,
                "Agent startup desktop preparation is pending"
            );
            PhaseBError::RetryAfter(Duration::from_millis(250))
        })?;
        worker.retain_startup_timing(&startup.agent.id, timing.finish());
        Ok(verified)
    }
    pub(in crate::sandbox::agent_worker::support) async fn inspect_claimed_runtime(
        &self,
        worker: &AgentWorker,
        lease: &ActiveOpLease,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        let startup = self.startup.as_deref().ok_or(AdapterError::AccessRevoked)?;
        let started = tokio::time::Instant::now();
        let inspected = inspection_park::observe(
            &startup.agent,
            &startup.sandbox,
            Some(lease),
            None,
            crate::sandbox::runtime_attachment::inspect_bound_runtime_after(
                worker.dependencies.adapter.as_ref(),
                &startup.sandbox,
                &worker.config.deployment_id,
                &layer3_adapter::InspectionAdmission::claimed_agent_start(),
            ),
        )
        .await;
        if lease.phase == OpExecPhase::Executing {
            worker.observe_runtime_startup(&startup.sandbox, started, &inspected);
        }
        let (runtime, _) = inspected?;
        // A fresh StartAgent claim (op_fence == originating_fence) cannot have
        // consumed an inspection park; only a retry claim can carry one.
        if lease.phase == OpExecPhase::Executing && lease.op_fence > lease.originating_fence() {
            worker
                .confirm_inspection(&startup.agent, &startup.sandbox, lease)
                .await
                .map_err(|_| {
                    AdapterError::Unavailable("Agent inspection handoff is unconfirmed".into())
                })?;
        }
        Ok(runtime)
    }
    fn expected_open_resources(&self, effect_key: &str) -> Option<PreparedAgentResources> {
        let startup = self.startup.as_deref()?;
        let options = crate::sandbox::runtime_mapping::runtime_options(
            &startup.agent,
            &startup.sandbox,
            &startup.worktree,
        );
        Some(PreparedAgentResources {
            agent_id: options.slot,
            worktree_path: options.working_directory,
            branch: format!("cma/{}-{effect_key}", self.worktree.name),
            base_commit: startup.workspace.resolved_commit.clone()?,
            home: options.home_directory,
        })
    }
    pub(in crate::sandbox) fn verify_open_reply(
        &self,
        reply: OpenAgentCompleteResponse,
        expected: &PreparedAgentResources,
        conversation_generation: u64,
        open_request_sha256: &str,
    ) -> Result<VerifiedAgentOpen, PhaseBError> {
        let QuiescenceTarget::AgentSlot {
            slot,
            authority_fence,
            ..
        } = &self.context.quiescence_target
        else {
            return Err(PhaseBError::Fatal);
        };
        let key = self
            .context
            .keys()
            .supervisor_operation_key("open_agent_complete");
        let resources = &reply.receipt.resources;
        let conversation_id: &str = reply.receipt.conversation_id.0.as_ref();
        if reply.authority_fence != *authority_fence
            || reply.receipt.rt_op_id != key.as_str()
            || resources.agent_id.as_str() != slot
            || resources != expected
            || conversation_id.is_empty()
            || conversation_id.len() > 512
            || conversation_id.trim() != conversation_id
            || conversation_id.chars().any(char::is_control)
        {
            return Err(PhaseBError::Fatal);
        }
        Ok(VerifiedAgentOpen(AgentStartupReady {
            agent_id: AgentId(slot.clone()),
            effect_key: reply.receipt.rt_op_id,
            open_request_sha256: open_request_sha256.to_owned(),
            authority_fence: reply.authority_fence,
            runtime_generation: conversation_generation,
            conversation_id: conversation_id.to_string(),
            worktree_path: reply.receipt.resources.worktree_path,
            worktree_branch: reply.receipt.resources.branch,
            worktree_base_commit: reply.receipt.resources.base_commit,
        }))
    }
    pub(in crate::sandbox) fn matches_provenance(
        &self,
        provenance: &MutationProvenance,
        authority: u64,
    ) -> bool {
        let QuiescenceTarget::AgentSlot { boot_id, .. } = &self.context.quiescence_target else {
            return false;
        };
        provenance.runtime.sandbox_id == self.context.sandbox_id.as_str()
            && provenance.runtime.generation == self.context.runtime_generation
            && provenance.runtime.boot_id == *boot_id
            && provenance.workspace_id.as_deref() == Some(self.workspace_id.as_str())
            && !self.home_identity.is_empty()
            && provenance.runtime.home_identity == self.home_identity
            && provenance.originating_fence > 0
            && provenance.originating_fence <= authority
            && self.context.keys()
                == DeterministicKeyTree::new(
                    self.context.resource_id(),
                    self.context.lease.op_id.as_str(),
                    provenance.originating_fence,
                )
    }
}
