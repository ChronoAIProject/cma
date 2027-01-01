use super::{
    support::{validate_runtime_skills, validate_skills},
    AgentWorker,
};
use cma_sandbox_ops::agent_worker::{
    live_skill_publication::SkillPublication,
    skill_publication::current_skill_fence,
    skill_publication_rules::{
        live_skill_mutation_counters, live_skill_needs_restored, live_skill_origin_is_current,
        live_skill_parents_ready,
        live_skill_preparation_retry, live_skill_release_matches, live_skill_reply_matches,
        live_skill_runtime, LiveSkillRetry,
    },
    skill_request,
};
use layer2_core::{
    operation_keys::DeterministicKeyTree,
    rfc3339_at,
    sandbox::store::{AgentSkillResultGuard, AgentWorkMutation, SandboxStoreError},
    sandbox::{Agent, AgentLogKind, AgentSkillInstallStatus as Status},
};
use layer3_adapter::wire::v4::{
    InstallSkillPayload, InstallSkillRequest, MutationProvenance, RuntimeIdentity,
};
use std::time::SystemTime;

impl AgentWorker {
    pub(super) async fn install_skill(
        &self,
        mut agent: Agent,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let started = tokio::time::Instant::now();
        let fence = self.skill_claim_fence(&agent, now)?;
        let installation = agent
            .work
            .pending_skill()
            .cloned()
            .ok_or(SandboxStoreError::Conflict)?;
        let origin = installation
            .origin
            .as_ref()
            .filter(|origin| {
                live_skill_origin_is_current(&origin.operation_id, origin.originating_fence, fence)
            })
            .ok_or(SandboxStoreError::Conflict)?;
        let context = match self.context(&agent).await {
            Ok(context)
                if live_skill_parents_ready(
                    context.sandbox.status,
                    live_skill_needs_restored(context.sandbox.status)
                        .then(|| context.sandbox.restored_connection_is_ready(&agent)),
                    context.sandbox.credential.delivered,
                    context.workspace.status,
                    context.worktree.status,
                ) =>
            {
                context
            }
            Err(failure) if failure.is_runtime_hold() => {
                return self
                    .retry_skill_hold(agent, &failure, now + started.elapsed())
                    .await;
            }
            _ => return self.retry_skill(agent, now + started.elapsed()).await,
        };
        let mut guard = AgentSkillResultGuard::capture(
            &agent,
            &context.sandbox,
            &context.workspace,
            &context.worktree,
        )?;
        let references = vec![installation.reference.clone()];
        let material = match installation.material {
            Some(material) => vec![material],
            None => match self
                .dependencies
                .skills
                .resolve(&context.sandbox, &references)
                .await
            {
                Ok(material) => material,
                Err(super::super::agent_skills::AgentSkillResolutionError::Unavailable(_)) => {
                    return self.retry_skill(agent, now + started.elapsed()).await
                }
                Err(_) => {
                    return self
                        .finish_skill(
                            agent,
                            Some("skill_not_accessible_or_version_invalid"),
                            &guard,
                            now + started.elapsed(),
                        )
                        .await
                }
            },
        };
        if validate_skills(&references, &material).is_err()
            || !live_skill_release_matches(
                references[0].version.as_deref(),
                material.first().map(|skill| skill.version.as_str()),
            )
        {
            return self
                .finish_skill(
                    agent,
                    Some("skill_material_invalid"),
                    &guard,
                    now + started.elapsed(),
                )
                .await;
        }
        let runtime_skills = match self.dependencies.skills.runtime_skills(&material) {
            Ok(skills) if validate_runtime_skills(&material, &skills).is_ok() => skills,
            _ => {
                return self
                    .finish_skill(
                        agent,
                        Some("skill_material_invalid"),
                        &guard,
                        now + started.elapsed(),
                    )
                    .await
            }
        };
        // Commit immutable material before the first runtime request. A worker crash
        // or lost response subsequently replays the identical operation and hash.
        if agent
            .work
            .live_skills
            .last()
            .expect("present")
            .material
            .is_none()
        {
            let previous = agent.clone();
            agent.work.live_skills.last_mut().expect("present").material =
                Some(material[0].clone());
            agent = self
                .commit_skill(previous, agent, Vec::new(), now + started.elapsed())
                .await?;
            guard = AgentSkillResultGuard::capture(
                &agent,
                &context.sandbox,
                &context.workspace,
                &context.worktree,
            )?;
        }
        let previous = match &installation.previous {
            Some(material) => match self
                .dependencies
                .skills
                .runtime_skills(std::slice::from_ref(material))
            {
                Ok(skills)
                    if validate_runtime_skills(std::slice::from_ref(material), &skills).is_ok() =>
                {
                    Some(skills[0].clone())
                }
                _ => {
                    return self
                        .finish_skill(
                            agent,
                            Some("skill_material_invalid"),
                            &guard,
                            now + started.elapsed(),
                        )
                        .await
                }
            },
            None => None,
        };
        let install = skill_request::request(&agent, runtime_skills[0].clone(), previous);
        let binding = context.sandbox.runtime.as_ref().map(|binding| {
            (
                binding.runtime_id.as_str(),
                binding.provision_generation,
                binding.boot_id.as_deref(),
            )
        });
        let (generation, boot_id) = live_skill_runtime(binding, context.runtime.as_str())
            .ok_or(SandboxStoreError::Conflict)?;
        let home_identity = context
            .sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .ok_or(SandboxStoreError::Conflict)?
            .identity()
            .map_err(|_| SandboxStoreError::Conflict)?;
        let key = DeterministicKeyTree::new(
            agent.id.as_str(),
            &origin.operation_id,
            origin.originating_fence,
        )
        .supervisor_operation_key("install_skill");
        let request = InstallSkillRequest::new_v4(
            fence,
            InstallSkillPayload {
                rt_op_id: key.to_string(),
                install,
            },
            MutationProvenance {
                originating_fence: origin.originating_fence,
                runtime: RuntimeIdentity {
                    sandbox_id: context.sandbox.id.to_string(),
                    generation,
                    home_identity,
                    boot_id: boot_id.to_owned(),
                },
                workspace_id: Some(context.workspace.id.to_string()),
            },
        );
        let upgrade = request.request.install.upgrade.is_some();
        let observed = SkillPublication::capture(&agent, &context)?;
        observed
            .confirm(
                self.dependencies.store.as_ref(),
                self.config.ownership.is_some(),
                &self.config.holder,
                now + started.elapsed(),
            )
            .await?;
        let error = match self
            .dependencies
            .adapter
            .install_skill(&context.runtime, &request)
            .await
        {
            Ok(reply)
                if live_skill_reply_matches(
                    fence,
                    reply.authority_fence,
                    key.as_str(),
                    &reply.receipt.rt_op_id,
                ) && reply.receipt.installed.matches(&request.request.install) =>
            {
                None
            }
            Ok(_)
            | Err(
                layer3_adapter::AdapterError::AccessRevoked
                | layer3_adapter::AdapterError::StaleFence { .. },
            ) => {
                return Err(SandboxStoreError::Conflict);
            }
            Err(layer3_adapter::AdapterError::Unsupported(_)) => Some(
                if upgrade {
                    "runtime_skill_version_upgrade_unsupported"
                } else {
                    "runtime_skill_install_unsupported"
                }
                .to_owned(),
            ),
            Err(layer3_adapter::AdapterError::SkillUpgradeRefused(reason)) => {
                Some(format!("{}: {reason}", reason.code()))
            }
            Err(layer3_adapter::AdapterError::Rejected(_)) => Some(
                if upgrade {
                    "runtime_skill_upgrade_rejected"
                } else {
                    "runtime_skill_install_rejected"
                }
                .to_owned(),
            ),
            Err(layer3_adapter::AdapterError::OperationIdentityConflict(_)) if upgrade => {
                Some("runtime_skill_upgrade_conflict".to_owned())
            }
            Err(
                error @ (layer3_adapter::AdapterError::RuntimeLedgerHold(_)
                | layer3_adapter::AdapterError::RuntimeStartupHold(_)),
            ) => {
                return self
                    .retry_skill_hold(
                        agent,
                        &super::support::adapter_failure(error),
                        now + started.elapsed(),
                    )
                    .await;
            }
            Err(_) => return self.retry_skill(agent, now + started.elapsed()).await,
        };
        observed
            .publish(
                self.dependencies.store.as_ref(),
                self.config.ownership.is_some(),
                &self.config.holder,
                now + started.elapsed(),
                |agent, guard, at| self.finish_skill(agent, error.as_deref(), guard, at),
            )
            .await
    }

    async fn retry_skill_hold(
        &self,
        agent: Agent,
        failure: &super::support::WorkerFailure,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        // A live skill holds an independent work claim. Runtime backpressure
        // defers that claim without spending an upgrade preparation attempt.
        self.schedule_skill_retry(agent, failure, now, false).await
    }

    async fn retry_skill(&self, agent: Agent, now: SystemTime) -> Result<(), SandboxStoreError> {
        // Lifecycle reconnection can reset worker attempts; the admitted skill
        // owns its preparation budget. Pinned material requires runtime evidence.
        let latest = agent.work.live_skills.last().map(|item| {
            (item.previous.is_some(), item.material.is_some(), item.preparation_retries)
        });
        let retry = live_skill_preparation_retry(
            latest,
            layer3_adapter::MAX_AGENT_SKILL_UPGRADE_PREPARATION_ATTEMPTS,
        );
        if retry == LiveSkillRetry::PreparationExhausted {
            let context = self
                .context(&agent)
                .await
                .map_err(|_| SandboxStoreError::Conflict)?;
            let guard = AgentSkillResultGuard::capture(
                &agent,
                &context.sandbox,
                &context.workspace,
                &context.worktree,
            )?;
            let reason = layer3_adapter::AgentSkillUpgradeRefusal::PreparationExhausted;
            return self
                .finish_skill(
                    agent,
                    Some(&format!("{}: {reason}", reason.code())),
                    &guard,
                    now,
                )
                .await;
        }
        let failure = super::support::WorkerFailure::retryable(
            "agent_skill_installation_unavailable",
            "live skill installation requires retry",
        );
        let count_preparation_retry = retry == LiveSkillRetry::CountPreparation;
        self.schedule_skill_retry(agent, &failure, now, count_preparation_retry)
            .await
    }

    async fn schedule_skill_retry(
        &self,
        agent: Agent,
        failure: &super::support::WorkerFailure,
        now: SystemTime,
        count_preparation_retry: bool,
    ) -> Result<(), SandboxStoreError> {
        let decision = self.retry_decision(&agent, failure, self.config.retry_delay);
        let telemetry = self.config.work_retry_policy_enabled.then(|| {
            crate::sandbox::work_retry::RetryTelemetry::agent(
                &agent,
                failure.retry_kind(),
                decision,
                now + decision.delay,
            )
        });
        let mut next = agent.clone();
        if count_preparation_retry {
            next.work
                .live_skills
                .last_mut()
                .expect("present")
                .preparation_retries += 1;
        }
        let fence = self.skill_claim_fence(&agent, now)?;
        next.work
            .retry(&self.config.holder, fence, rfc3339_at(now + decision.delay))
            .map_err(|_| SandboxStoreError::Conflict)?;
        self.commit_skill(agent, next, Vec::new(), now).await?;
        if let Some(telemetry) = telemetry {
            telemetry.published();
        }
        Ok(())
    }
    async fn finish_skill(
        &self,
        agent: Agent,
        error: Option<&str>,
        guard: &AgentSkillResultGuard,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let mut next = agent.clone();
        let installation = next
            .work
            .live_skills
            .last_mut()
            .expect("durable skill intent");
        installation.status = if error.is_some() {
            Status::Failed
        } else {
            Status::Installed
        };
        installation.error = error.map(str::to_owned);
        let log = AgentLogKind::SkillInstallationChanged {
            skill_id: installation.reference.id.as_str().into(),
            status: installation.status,
        };
        next.work.lease = None;
        next.work.ready_at = rfc3339_at(now);
        next.work.attempts = 0;
        next.work.cleanup_not_before = None;
        let mutation = self.skill_mutation(agent, next, vec![log], now)?;
        self.dependencies
            .store
            .commit_agent_skill_result(mutation, guard.clone())
            .await
    }
    async fn commit_skill(
        &self,
        current: Agent,
        next: Agent,
        logs: Vec<AgentLogKind>,
        now: SystemTime,
    ) -> Result<Agent, SandboxStoreError> {
        let mutation = self.skill_mutation(current, next, logs, now)?;
        let next = mutation.agent.clone();
        self.dependencies.store.commit_agent_work(mutation).await?;
        Ok(next)
    }

    fn skill_mutation(
        &self,
        current: Agent,
        mut next: Agent,
        logs: Vec<AgentLogKind>,
        now: SystemTime,
    ) -> Result<AgentWorkMutation, SandboxStoreError> {
        let stamp = rfc3339_at(now);
        next.updated_at = stamp.clone();
        let (revision, sequence) = live_skill_mutation_counters(
            current.revision,
            current.conversation.last_seq,
            logs.len() as u64,
        )
        .ok_or(SandboxStoreError::Conflict)?;
        next.revision = revision;
        next.conversation.last_seq = sequence;
        Ok(AgentWorkMutation {
            expected_agent_revision: current.revision,
            holder: self.config.holder.clone(),
            fence: self.skill_claim_fence(&current, now)?,
            agent: next,
            worktree: None,
            appended_at: stamp,
            sandbox_event: None,
            agent_logs: logs,
        })
    }

    fn skill_claim_fence(&self, agent: &Agent, now: SystemTime) -> Result<u64, SandboxStoreError> {
        current_skill_fence(agent, &self.config.holder, now).ok_or(SandboxStoreError::Conflict)
    }
}
