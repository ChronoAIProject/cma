use std::time::Duration;

use cma_operation_runner::fenced_timeout::startup_open::{
    startup_checkout_detail_offset, startup_open_continuation, startup_open_payload,
    StartupOpenContinuation, StartupOpenFailure, StartupOpenPayload,
};
use cma_operation_runner::fenced_timeout::{
    require_startup_open_material, require_startup_open_pin, startup_agent_slot,
    startup_expected_open_resources,
    startup_notice_action, startup_notice_read, startup_open_ready_from_response,
    startup_open_route, StartupAgentSlot, StartupNoticeAction, StartupNoticeRead,
    StartupOpenMaterialRefusal, StartupOpenPinRefusal, StartupOpenRoute,
};
use cma_operation_runner::receiver::{
    startup_conversation_generation, startup_inspection_completion,
    startup_open_request_matches, startup_provenance_matches, StartupOpenIdentity, StartupProvenance,
};
use layer3_adapter::codex::{render_open_agent_plan, CodexConfig};
use layer3_adapter::wire::v4::{
    MutationProvenance, OpenAgentCompleteRequest, OpenAgentCompleteResponse,
    PreparedAgentResources, ReadOpenAgentNoticePayload, ReadOpenAgentNoticeRequest,
    RuntimeIdentity,
};
use layer3_adapter::{AdapterError, AgentHomeRequest, RuntimeHandle};

use super::{
    ActiveOpLease, AgentOpenError, AgentOperationClaim, AgentWorker, PhaseBError,
    SandboxStoreError, VerifiedAgentOpen,
};
use crate::sandbox::agent_worker::support::lifecycle_failure::StartupAttemptPersistence;
use crate::sandbox::agent_worker::{
    inspection_park, ledger_telemetry, startup_timing::StartupTiming, support::adapter_failure,
};
use crate::sandbox::runtime_attachment::open_agent_once;
use crate::store::startup_open::{StartupSkillFailure, StartupWorktreeRefusal, INVALID_SKILL_PIN};
use layer2_core::sandbox::AgentEffect;

mod direct;

impl From<PhaseBError> for AgentOpenError {
    fn from(error: PhaseBError) -> Self {
        Self(StartupOpenFailure::Effect(error))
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
            AdapterError::StaleFence { .. } => Self(StartupOpenFailure::StaleFence),
            AdapterError::AccessRevoked => Self(StartupOpenFailure::Superseded),
            error @ AdapterError::RuntimeStartupHold(_) => {
                ledger_telemetry::observe(&adapter_failure(error));
                Self(StartupOpenFailure::StartupHold)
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
    // formal: blocked — Apply fenced_timeout::startup_open::startup_open_payload before rendering or replay. Use startup_conversation_generation and startup_open_request_matches before pinning, require_startup_open_pin before dispatch, fenced_timeout::startup_open::startup_open_continuation before inspection, and fenced_timeout::startup_notice_read and startup_notice_action around the awaited notice write. | sandbox::agent_worker_tests::first_message_contention_tests::completed_open_cannot_publish_after_parent_or_lease_custody_changes
    pub(super) async fn open(
        &self,
        worker: &AgentWorker,
        config: &CodexConfig,
        persistence: &dyn StartupAttemptPersistence,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<VerifiedAgentOpen, AgentOpenError> {
        let StartupAgentSlot { slot, authority_fence, boot_id, .. } =
            startup_agent_slot(&self.context.quiescence_target).ok_or(PhaseBError::Fatal)?;
        let material = require_startup_open_material(persistence.open_material().await)
            .map_err(|refusal| match refusal {
                StartupOpenMaterialRefusal::StaleFence => AgentOpenError(StartupOpenFailure::StaleFence),
                StartupOpenMaterialRefusal::Store(error) => error.into(),
            })?;
        if !scope_is_current() {
            return Err(AgentOpenError(StartupOpenFailure::Superseded));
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
                boot_id: boot_id.to_owned(),
            },
            workspace_id: Some(self.workspace_id.to_string()),
        };
        if !self.matches_provenance(&provenance, authority_fence) {
            return Err(PhaseBError::Fatal.into());
        }
        let startup = self.startup.as_deref().ok_or(AgentOpenError(StartupOpenFailure::Superseded))?;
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
            return Err(AgentOpenError(StartupOpenFailure::Skill(StartupSkillFailure::Missing)));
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
        let payload = startup_open_payload(material.payload, work.resolved_skills.as_ref());
        let (payload, resolved_skills) = match payload {
            StartupOpenPayload::Replay(payload) => {
                use crate::sandbox::agent_worker::support::mapping::valid_runtime_skill_locator;
                if !payload
                    .resources
                    .skills
                    .iter()
                    .all(|skill| valid_runtime_skill_locator(&skill.source_url))
                {
                    return Err(AgentOpenError(StartupOpenFailure::Skill(StartupSkillFailure::Invalid)));
                }
                (payload, None)
            }
            StartupOpenPayload::Build(retained_skills) => {
                use crate::sandbox::agent_skills::AgentSkillResolutionError;
                let resolver = &worker.dependencies.skills;
                let resolve_error = |error| match error {
                    AgentSkillResolutionError::Unavailable(_) => {
                        PhaseBError::RetryAfter(Duration::from_millis(250)).into()
                    }
                    AgentSkillResolutionError::NotFound(_) => {
                        AgentOpenError(StartupOpenFailure::Skill(StartupSkillFailure::NotFound))
                    }
                    AgentSkillResolutionError::Invalid(_) => {
                        AgentOpenError(StartupOpenFailure::Skill(StartupSkillFailure::Invalid))
                    }
                };
                let resolved = match retained_skills {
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
                .map_err(|_| AgentOpenError(StartupOpenFailure::Skill(StartupSkillFailure::Invalid)))?;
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
            StartupOpenPinRefusal::StaleFence => AgentOpenError(StartupOpenFailure::StaleFence),
            StartupOpenPinRefusal::Superseded => AgentOpenError(StartupOpenFailure::Superseded),
            StartupOpenPinRefusal::Store(error) => match error {
                SandboxStoreError::InvalidTransaction(INVALID_SKILL_PIN) => {
                    AgentOpenError(StartupOpenFailure::Skill(StartupSkillFailure::Invalid))
                }
                SandboxStoreError::Conflict => error.into(),
                // Unknown publication requires durable readback before this
                // claim may retry or start rollback.
                error => AgentOpenError(StartupOpenFailure::Write(error)),
            },
        })?;
        timing.completed("open_intent");
        let open_request_sha256 =
            layer2_core::profiles::content_digest(&payload).map_err(|_| PhaseBError::Fatal)?;
        let request = OpenAgentCompleteRequest::new_v4(authority_fence, payload, provenance);
        let open_permits = worker.acquire_open_permits(&self.context.sandbox_id).await;
        if !scope_is_current() {
            return Err(AgentOpenError(StartupOpenFailure::Superseded));
        }
        let adapter = worker.dependencies.adapter.as_ref();
        let route = startup_open_route(
            startup.sandbox.profile.content.model_access,
            self.context.lease.phase,
        );
        let direct_reply = if matches!(route, StartupOpenRoute::TryDirect) {
            self.try_direct_open(
                worker,
                (startup, boot_id),
                (&request, options.clone()),
                &mut timing,
                scope_is_current,
            )
            .await?
        } else {
            None
        };
        let reply = match startup_open_continuation(route, direct_reply) {
            StartupOpenContinuation::UseDirect(reply) => reply,
            StartupOpenContinuation::Inspect { poll_notice } => {
                if !scope_is_current() {
                    return Err(AgentOpenError(StartupOpenFailure::Superseded));
                }
                let runtime = self
                    .inspect_claimed_runtime(worker, &self.context.lease)
                    .await?;
                timing.completed("open_context");
                if !scope_is_current() {
                    return Err(AgentOpenError(StartupOpenFailure::Superseded));
                }
                let opening = open_agent_once(adapter, &runtime, &request, options);
                if poll_notice {
                    let notice = ReadOpenAgentNoticeRequest::new_v4(
                        authority_fence,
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
                                return AgentOpenError(StartupOpenFailure::Superseded);
                            }
                            let reply = match adapter.read_open_agent_notice(&runtime, &notice).await {
                                Ok(reply) => reply,
                                Err(AdapterError::Unavailable(_)) => continue,
                                Err(error) => return error.into(),
                            };
                            let challenge = match startup_notice_read(notice.request_identity(), reply)
                            {
                                StartupNoticeRead::InvalidReply => {
                                    return AgentOpenError(StartupOpenFailure::Effect(PhaseBError::Fatal));
                                }
                                StartupNoticeRead::Pending => continue,
                                StartupNoticeRead::Publish(challenge) => challenge,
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
                                        return AgentOpenError(StartupOpenFailure::Superseded)
                                    }
                                    StartupNoticeAction::StaleFence => {
                                        return AgentOpenError(StartupOpenFailure::StaleFence)
                                    }
                                },
                                Err(
                                    SandboxStoreError::Conflict | SandboxStoreError::Unavailable(_),
                                ) => {}
                                Err(error) => return AgentOpenError(StartupOpenFailure::Write(error)),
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
            }
        };
        let reply = reply.map_err(|error| {
            // Only the Open receiver can attest that checkout ended before Home or launch.
            if let AdapterError::Rejected(message) = &error {
                if let Some(offset) = startup_checkout_detail_offset(message.as_bytes()) {
                    // A matched ASCII prefix ends at a UTF-8 character boundary.
                    let detail = &message[offset..];
                    return AgentOpenError(StartupOpenFailure::Worktree(StartupWorktreeRefusal {
                        effect_key: key.to_string(),
                        request_sha256: open_request_sha256.clone(),
                        detail: detail.to_owned(),
                        observed_on_purge: false,
                    }));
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
            return Err(AgentOpenError(StartupOpenFailure::Superseded));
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
    // formal: blocked — Await runtime inspection, then apply receiver::startup_inspection_completion to the original result and observed lease before telemetry and the optional Store confirmation.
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
        let completion = startup_inspection_completion(lease.observe(), &inspected);
        if completion.record_startup {
            worker.observe_runtime_startup(&startup.sandbox, started, &inspected);
        }
        let (runtime, _) = inspected?;
        // A fresh StartAgent claim (op_fence == originating_fence) cannot have
        // consumed an inspection park; only a retry claim can carry one.
        if completion.confirm_handoff {
            worker
                .confirm_inspection(&startup.agent, &startup.sandbox, lease)
                .await
                .map_err(|_| {
                    AdapterError::Unavailable("Agent inspection handoff is unconfirmed".into())
                })?;
        }
        Ok(runtime)
    }
    // formal: core — Project the retained claim, runtime options, formatted branch and Workspace commit into fenced_timeout::startup_expected_open_resources. | fenced_timeout::startup_expected_open_resources
    fn expected_open_resources(&self, effect_key: &str) -> Option<PreparedAgentResources> {
        let observed = self.startup.as_deref().map(|startup| {
            let options = crate::sandbox::runtime_mapping::runtime_options(
                &startup.agent,
                &startup.sandbox,
                &startup.worktree,
            );
            let branch = format!("cma/{}-{effect_key}", self.worktree.name);
            (options, branch, startup.workspace.resolved_commit.clone())
        });
        startup_expected_open_resources(observed)
    }
    // formal: core — Pass the original Open response and request facts to startup_open_ready_from_response. | fenced_timeout::startup_open_ready
    pub(in crate::sandbox) fn verify_open_reply(
        &self,
        reply: OpenAgentCompleteResponse,
        expected: &PreparedAgentResources,
        conversation_generation: u64,
        open_request_sha256: &str,
    ) -> Result<VerifiedAgentOpen, PhaseBError> {
        let key = self
            .context
            .keys()
            .supervisor_operation_key("open_agent_complete");
        startup_open_ready_from_response(
            &self.context.quiescence_target,
            key.as_str(),
            expected,
            &reply,
            open_request_sha256,
            conversation_generation,
        )
        .map(VerifiedAgentOpen)
        .ok_or(PhaseBError::Fatal)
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
