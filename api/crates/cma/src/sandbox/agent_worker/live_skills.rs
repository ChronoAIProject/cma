use super::{
    support::{validate_runtime_skills, validate_skills},
    AgentWorker,
};
use layer2_core::{
    agent_ownership::execution_authority,
    operation_keys::DeterministicKeyTree,
    rfc3339_at,
    sandbox::store::{AgentSkillResultGuard, AgentWorkMutation, SandboxStoreError},
    sandbox::{
        Agent, AgentLogKind, AgentSkillInstallStatus as Status, AgentStatus, SandboxStatus,
        WorkspaceStatus, WorktreeStatus,
    },
};
use layer3_adapter::owner_protocol::TransportAuthority;
use layer3_adapter::wire::v4::{
    InstallSkillPayload, InstallSkillRequest, MutationProvenance, RuntimeIdentity,
};
#[path = "skill_publication.rs"]
mod publication;
use publication::SkillPublication;

#[path = "skill_request.rs"]
mod skill_request;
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
            .live_skills
            .last()
            .filter(|skill| skill.status == Status::Pending)
            .cloned()
            .ok_or(SandboxStoreError::Conflict)?;
        let origin = installation
            .origin
            .as_ref()
            .filter(|origin| {
                !origin.operation_id.is_empty() && (1..=fence).contains(&origin.originating_fence)
            })
            .ok_or(SandboxStoreError::Conflict)?;
        let context = match self.context(&agent).await {
            Ok(context)
                if (context.sandbox.status == SandboxStatus::Active
                    || context.sandbox.restored_connection_is_ready(&agent))
                    && context.sandbox.credential.delivered
                    && context.workspace.status == WorkspaceStatus::Ready
                    && context.worktree.status == WorktreeStatus::Ready =>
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
        let guard = AgentSkillResultGuard::capture(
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
            || material.first().is_none_or(|skill| {
                references[0].version.as_deref() != Some(skill.version.as_str())
            })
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
        let runtime = context
            .sandbox
            .runtime
            .as_ref()
            .filter(|binding| binding.runtime_id == context.runtime.as_str())
            .ok_or(SandboxStoreError::Conflict)?;
        let generation = runtime
            .provision_generation
            .filter(|generation| *generation > 0)
            .ok_or(SandboxStoreError::Conflict)?;
        let boot_id = runtime.boot_id.clone().ok_or(SandboxStoreError::Conflict)?;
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
                    boot_id,
                },
                workspace_id: Some(context.workspace.id.to_string()),
            },
        );
        let upgrade = request.request.install.upgrade.is_some();
        let observed = SkillPublication::capture(&agent, &context)?;
        let store = &self.dependencies.store;
        let (current, sandbox, workspace, worktree) = tokio::try_join!(
            store.get_agent(&agent.id),
            store.get_sandbox(&agent.sandbox_id),
            store.get_workspace(&agent.workspace_id),
            store.get_worktree(&agent.worktree_id),
        )?;
        let current = current.ok_or(SandboxStoreError::NotFound)?;
        guard.validate(
            &current,
            &sandbox.ok_or(SandboxStoreError::NotFound)?,
            &workspace.ok_or(SandboxStoreError::NotFound)?,
            &worktree.ok_or(SandboxStoreError::NotFound)?,
        )?;
        if current.work != agent.work
            || current.work.lease.as_ref().is_none_or(|lease| {
                layer2_core::seconds_from_rfc3339(&lease.expires_at).is_none_or(|expires| {
                    now + started.elapsed()
                        >= SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(expires)
                })
            })
        {
            return Err(SandboxStoreError::Conflict);
        }
        let authority = execution_authority();
        if self.config.ownership.is_some() {
            let authority = authority.as_ref().ok_or(SandboxStoreError::Conflict)?;
            if authority.token.agent_id != agent.id || !authority.is_current() {
                return Err(SandboxStoreError::Conflict);
            }
            authority
                .check()
                .await
                .map_err(|_| SandboxStoreError::Conflict)?;
        }
        let error = match self
            .dependencies
            .adapter
            .install_skill(&context.runtime, &request)
            .await
        {
            Ok(reply)
                if reply.authority_fence == fence
                    && reply.receipt.rt_op_id == key.as_str()
                    && reply.receipt.installed.matches(&request.request.install) =>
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
        self.publish_skill_result(observed, error.as_deref(), now + started.elapsed())
            .await
    }

    async fn retry_skill_hold(
        &self,
        agent: Agent,
        failure: &super::support::WorkerFailure,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let delay = self.failure_retry_delay(&agent, failure);
        self.retry_runtime_hold_at(agent, now, now + delay, failure.is_startup_hold())
            .await
    }

    async fn retry_skill(&self, agent: Agent, now: SystemTime) -> Result<(), SandboxStoreError> {
        // Lifecycle reconnection can reset worker attempts; the admitted skill
        // owns its preparation budget. Pinned material requires runtime evidence.
        let preparing = agent
            .work
            .live_skills
            .last()
            .filter(|item| item.previous.is_some() && item.material.is_none());
        if preparing.is_some_and(|item| {
            item.preparation_retries
                >= layer3_adapter::MAX_AGENT_SKILL_UPGRADE_PREPARATION_ATTEMPTS - 1
        }) {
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
        let decision = self.retry_decision(&agent, &failure, self.config.retry_delay);
        let telemetry = self.config.work_retry_policy_enabled.then(|| {
            crate::sandbox::work_retry::RetryTelemetry::agent(
                &agent,
                failure.retry_kind(),
                decision,
                now + decision.delay,
            )
        });
        let mut next = agent.clone();
        if preparing.is_some() {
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
        next.revision = current
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        next.conversation.last_seq = current
            .conversation
            .last_seq
            .checked_add(logs.len() as u64)
            .ok_or(SandboxStoreError::Conflict)?;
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
        if agent.status != AgentStatus::Ready
            || agent.requested_stop_reason.is_some()
            || agent.deleted_at.is_some()
            || agent.operation_lease().is_some()
        {
            return Err(SandboxStoreError::Conflict);
        }
        agent
            .work
            .lease
            .as_ref()
            .filter(|lease| {
                lease.holder == self.config.holder
                    && lease.fence > 0
                    && layer2_core::seconds_from_rfc3339(&lease.expires_at).is_some_and(|expires| {
                        now < SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(expires)
                    })
            })
            .map(|lease| lease.fence)
            .ok_or(SandboxStoreError::Conflict)
    }
}
