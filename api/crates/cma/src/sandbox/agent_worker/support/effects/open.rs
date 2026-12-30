use std::time::Duration;

use cma_operation_runner::fenced_timeout::{
    agent_reply_slot, require_startup_open_pin, startup_notice_action, startup_notice_reply_matches,
    StartupNoticeAction, StartupOpenPinRefusal,
};
use cma_operation_runner::receiver::{
    startup_conversation_generation, startup_inspection_needs_confirmation,
    startup_open_reply_matches, startup_open_request_matches, startup_provenance_matches,
    StartupOpenIdentity, StartupOpenResources, StartupProvenance,
};
use layer3_adapter::codex::{render_open_agent_plan, CodexConfig};
use layer3_adapter::wire::v4::{
    MutationProvenance, OpenAgentCompleteRequest, OpenAgentCompleteResponse,
    PreparedAgentResources, ReadOpenAgentNoticePayload, ReadOpenAgentNoticeRequest,
    RuntimeIdentity,
};
use layer3_adapter::{AdapterError, AgentHomeRequest, RuntimeHandle};

use super::{
    ActiveOpLease, AgentId, AgentOpenError, AgentOperationClaim, AgentStartupReady, AgentWorker,
    OpExecPhase, PhaseBError, QuiescenceTarget, SandboxStoreError, VerifiedAgentOpen,
};
use crate::sandbox::agent_worker::support::lifecycle_failure::StartupAttemptPersistence;
use crate::sandbox::agent_worker::{
    inspection_park, ledger_telemetry, startup_timing::StartupTiming, support::adapter_failure,
};
use crate::sandbox::runtime_attachment::open_agent_once;
use crate::store::startup_open::{StartupSkillFailure, StartupWorktreeRefusal, INVALID_SKILL_PIN};
use layer2_core::sandbox::AgentEffect;

mod direct;

// formal: no decision — Borrow every prepared resource field as text without a comparison.
fn startup_open_resources(resources: &PreparedAgentResources) -> StartupOpenResources<'_> {
    let PreparedAgentResources {
        agent_id,
        worktree_path,
        branch,
        base_commit,
        home,
    } = resources;
    StartupOpenResources {
        agent_slot: agent_id.as_str(),
        worktree_path,
        branch,
        base_commit,
        home,
    }
}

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
    // formal: blocked — Use startup_conversation_generation and startup_open_request_matches before pinning the request. Apply require_startup_open_pin before dispatch and startup_notice_reply_matches and startup_notice_action around the awaited notice write. | sandbox::agent_worker_tests::first_message_contention_tests::completed_open_cannot_publish_after_parent_or_lease_custody_changes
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
        let conversation_generation =
            startup_conversation_generation(startup.agent.conversation.runtime_generation)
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
        if !startup_open_request_matches(
            StartupOpenIdentity {
                key: key.as_str(),
                agent_slot: slot,
                workspace: &self.worktree.workspace,
                worktree: &self.worktree.name,
                base_commit: &expected.base_commit,
            },
            StartupOpenIdentity {
                key: &payload.rt_op_id,
                agent_slot: payload.resources.agent_id.as_str(),
                workspace: &payload.resources.worktree.workspace,
                worktree: &payload.resources.worktree.name,
                base_commit: &payload.resources.base,
            },
        ) {
            return Err(PhaseBError::Fatal.into());
        }
        let written = persistence
            .pin_open_payload(
                &self.context,
                &payload,
                &provenance,
                resolved_skills.as_deref(),
            )
            .await;
        require_startup_open_pin(written).map_err(|refusal| match refusal {
            StartupOpenPinRefusal::StaleFence => AgentOpenError::StaleFence,
            StartupOpenPinRefusal::Superseded => AgentOpenError::Superseded,
            StartupOpenPinRefusal::Store(error) => match error {
                SandboxStoreError::InvalidTransaction(INVALID_SKILL_PIN) => {
                    AgentOpenError::Skill(StartupSkillFailure::Invalid)
                }
                SandboxStoreError::Conflict => error.into(),
                // Unknown publication requires durable readback before this
                // claim may retry or start rollback.
                error => AgentOpenError::Write(error),
            },
        })?;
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
        let direct_reply = if !own_credentials && self.context.lease.phase == OpExecPhase::Executing
        {
            self.try_direct_open(
                worker,
                (startup, boot_id.as_str()),
                (&request, options.clone()),
                &mut timing,
                scope_is_current,
            )
            .await?
        } else {
            None
        };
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
                        if !startup_notice_reply_matches(
                            notice.request_identity(),
                            reply.reply_evidence(),
                        ) {
                            return AgentOpenError::Effect(PhaseBError::Fatal);
                        }
                        let Some(challenge) = reply.receipt.notice else {
                            continue;
                        };
                        match persistence
                            .publish_open_notice(&self.context, challenge)
                            .await
                        {
                            Ok(confirmed) => match startup_notice_action(confirmed) {
                                StartupNoticeAction::WaitForOpen => {
                                    return std::future::pending().await;
                                }
                                StartupNoticeAction::Superseded => {
                                    return AgentOpenError::Superseded
                                }
                                StartupNoticeAction::StaleFence => {
                                    return AgentOpenError::StaleFence
                                }
                            },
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
    // formal: blocked — Await runtime inspection before applying startup_inspection_needs_confirmation to the observed lease and awaiting Store confirmation.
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
        if startup_inspection_needs_confirmation(lease.observe()) {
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
    // formal: core — Use the typed reply to recover the pinned Agent slot, then check all Open evidence before constructing the Ready receipt. | receiver::startup_open_reply_matches
    pub(in crate::sandbox) fn verify_open_reply(
        &self,
        reply: OpenAgentCompleteResponse,
        expected: &PreparedAgentResources,
        conversation_generation: u64,
        open_request_sha256: &str,
    ) -> Result<VerifiedAgentOpen, PhaseBError> {
        let slot = agent_reply_slot(&self.context.quiescence_target, reply.reply_evidence())
            .ok_or(PhaseBError::Fatal)?;
        let key = self
            .context
            .keys()
            .supervisor_operation_key("open_agent_complete");
        let conversation_id: &str = reply.receipt.conversation_id.0.as_ref();
        if !startup_open_reply_matches(
            key.as_str(),
            slot,
            &startup_open_resources(expected),
            &reply.receipt.rt_op_id,
            &startup_open_resources(&reply.receipt.resources),
            conversation_id,
        ) {
            return Err(PhaseBError::Fatal);
        }
        Ok(VerifiedAgentOpen(AgentStartupReady {
            agent_id: AgentId(slot.to_owned()),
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
    // formal: core — Borrow the request's runtime, Workspace and origin and the claim's exact receiver context for startup_provenance_matches. | receiver::startup_provenance_matches
    pub(in crate::sandbox) fn matches_provenance(
        &self,
        provenance: &MutationProvenance,
        authority: u64,
    ) -> bool {
        startup_provenance_matches(
            self.context.receiver_claim(),
            self.workspace_id.as_str(),
            &self.home_identity,
            StartupProvenance {
                sandbox: &provenance.runtime.sandbox_id,
                generation: provenance.runtime.generation,
                boot: &provenance.runtime.boot_id,
                home: &provenance.runtime.home_identity,
                workspace: provenance.workspace_id.as_deref(),
                origin: provenance.originating_fence,
            },
            authority,
        )
    }
}
