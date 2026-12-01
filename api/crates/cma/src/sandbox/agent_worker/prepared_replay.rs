//! Verify and publish a prepared Agent resource transfer.
use std::time::SystemTime;

#[cfg(test)]
use layer2_core::rfc3339_at;
#[cfg(test)]
use layer2_core::sandbox::store::AgentWorkMutation;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Agent;
#[cfg(test)]
use layer2_core::sandbox::{AgentCleanupDebt, AgentLogKind, AgentWorkStep};
#[cfg(test)]
use layer3_adapter::wire::v4::PrepareAgentResourcesRequest;

use super::support::AgentContext;
#[cfg(test)]
use super::support::{
    adapter_failure, bump_log_sequence, claimed_fence, record_receipt, request_evidence,
    runtime_options, RequestEvidence, WorkerFailure,
};
use super::AgentWorker;

impl AgentWorker {
    pub(super) async fn replay_and_open_prepared(
        &self,
        _agent: Agent,
        _context: AgentContext,
        _now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        // ClaimPreparedSandbox owns the credential plan and original transfer
        // key. Keep the retained startup intact for that operation to resume.
        Err(SandboxStoreError::Unavailable(
            "prepared Agent is waiting for its owning Sandbox transfer".into(),
        ))
    }

    #[cfg(test)]
    async fn open_after_prepared_transfer(
        &self,
        completed: Agent,
        context: AgentContext,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let started = tokio::time::Instant::now();
        // Publication released the replay lease. Preserve the ordinary durable
        // claim for Open, including a new fence; another worker may win it.
        let at = now + started.elapsed();
        let Some(claimed) = self
            .dependencies
            .store
            .claim_agent_work(
                &completed.id,
                &self.config.holder,
                rfc3339_at(at),
                rfc3339_at(at + self.config.lease_duration),
            )
            .await?
        else {
            return Ok(());
        };
        let at = now + started.elapsed();
        if !same_prepared_open(&completed, &claimed) {
            // A concurrent owner command or another completed worker may have
            // changed the step. Execute its fresh claim without this observation.
            return Box::pin(self.execute(claimed, at)).await;
        }
        if !super::startup_publication::holds_startup_authority(&claimed, &self.config.holder, at) {
            return Err(SandboxStoreError::Conflict);
        }
        let result = self
            .attach_prepared_fixture(claimed.clone(), context, at)
            .await;
        self.finish_capacity_attempt(&claimed, result, now + started.elapsed())
            .await
    }

    #[cfg(test)]
    async fn attach_prepared_fixture(
        &self,
        agent: Agent,
        context: AgentContext,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let started = tokio::time::Instant::now();
        let context = match self.prepared_open_context(&agent, context).await {
            Ok(context) => context,
            Err(failure) => return self.handle_failure(agent, failure, now).await,
        };
        if agent.conversation.conversation_id.is_some()
            || agent.conversation.runtime_generation.is_some()
        {
            return Err(SandboxStoreError::Conflict);
        }
        let request = super::startup_support::initial_open_request(&agent, &context);
        let evidence = request_evidence(
            AgentWorkStep::OpenConversation,
            &request.operation_id,
            &request.request_sha256,
        );
        let mut agent = self
            .prepare_side_effect(
                agent,
                &evidence,
                None,
                &context.sandbox,
                now + started.elapsed(),
            )
            .await?;
        let fence = claimed_fence(&agent, &self.config.holder)?;
        let (channel, updates) = match self
            .attach_retained_startup(
                &mut agent,
                &context,
                fence,
                &request,
                now + started.elapsed(),
            )
            .await
        {
            Ok(attachment) => attachment,
            Err(failure) => {
                return self
                    .handle_context_failure(&context, agent, failure, now + started.elapsed())
                    .await;
            }
        };
        let conversation_id =
            super::startup_support::valid_conversation_id(channel.conversation_id)
                .map_err(|_| SandboxStoreError::Conflict)?;
        let attachment = self
            .attach(&agent, conversation_id, 1, channel.input, updates)
            .map_err(|_| SandboxStoreError::Conflict)?;
        let at = now + started.elapsed();
        let result = match self
            .publish_prepared_open_ready(&agent, &context, &evidence, &attachment, at)
            .await
        {
            Ok(true) => {
                self.publish_prepared_connection(&agent, &context, &attachment, at)
                    .await
            }
            Ok(false) | Err(SandboxStoreError::Conflict) => {
                self.retain_completed_open_after_conflict(
                    &agent,
                    &context.sandbox,
                    &request,
                    &attachment,
                    at,
                )
                .await
            }
            Err(error) => Err(error),
        };
        if result.is_err() {
            self.dependencies.registry.rollback(&attachment);
        }
        result
    }

    #[cfg(test)]
    pub(in crate::sandbox) async fn replay_and_open_prepared_for_test(
        &self,
        agent: Agent,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let context = self
            .startup_context(&agent)
            .await
            .map_err(|_| SandboxStoreError::Conflict)?;
        let request = self.prepared_fixture_request(&agent, &context)?;
        let Some(completed) = self
            .replay_prepared_resources(agent, &context, &request, now)
            .await?
        else {
            return Ok(());
        };
        self.open_after_prepared_transfer(completed, context, now)
            .await
    }

    #[cfg(test)]
    pub(in crate::sandbox) async fn replay_prepared_for_test(
        &self,
        agent: Agent,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let context = self
            .startup_context(&agent)
            .await
            .map_err(|_| SandboxStoreError::Conflict)?;
        let request = self.prepared_fixture_request(&agent, &context)?;
        self.replay_prepared_resources(agent, &context, &request, now)
            .await
            .map(|_| ())
    }

    #[cfg(test)]
    async fn replay_prepared_resources(
        &self,
        agent: Agent,
        context: &AgentContext,
        request: &PrepareAgentResourcesRequest,
        now: SystemTime,
    ) -> Result<Option<Agent>, SandboxStoreError> {
        let started = tokio::time::Instant::now();
        let mut timing = super::startup_timing::StartupTiming::new(&agent);
        // Pin the two legacy publication steps to the same v4 transfer.
        // The receiver applies both resources in one mutation.
        if agent.work.resolved_skills.as_deref() != Some(&[])
            || !agent.profile.content.skills.is_empty()
            || !crate::agent_lifecycle::guidance::is_prepared_prompt(
                &agent.profile.content.system_prompt,
            )
        {
            return Err(SandboxStoreError::Conflict);
        }
        let request_sha256 = layer2_core::profiles::content_digest(&request.request)
            .map_err(|_| SandboxStoreError::Conflict)?;
        let evidence = [
            request_evidence(
                AgentWorkStep::AddWorktree,
                &request.request.rt_op_id,
                &request_sha256,
            ),
            request_evidence(
                AgentWorkStep::MaterializeHome,
                &request.request.rt_op_id,
                &request_sha256,
            ),
        ];
        let agent = self
            .prepare_replay_pair(agent, context, &evidence, now)
            .await?;
        timing.completed("prepared_replay_intent");
        let fence = claimed_fence(&agent, &self.config.holder)?;
        if !super::startup_publication::holds_startup_authority(
            &agent,
            &self.config.holder,
            now + started.elapsed(),
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        if !context.agent_resource_preparation || request.authority_fence != fence {
            return Err(SandboxStoreError::Conflict);
        }
        let result = self
            .dependencies
            .adapter
            .prepare_agent_resources(&context.runtime, request)
            .await;
        let failure = match result {
            Ok(response)
                if response.authority_fence == fence
                    && response.receipt.rt_op_id == request.request.rt_op_id
                    && response.receipt.conversation_id == request.request.conversation_id
                    && !response.receipt.output_stream_id.is_nil()
                    && response.receipt.resources.agent_id.as_str() == agent.id.as_str()
                    && response.receipt.resources.worktree_path == context.worktree.path
                    && response.receipt.resources.base_commit == context.worktree.base_commit
                    && response.receipt.resources.home
                        == runtime_options(&agent, &context.sandbox, &context.worktree)
                            .home_directory =>
            {
                None
            }
            Ok(_) => Some(WorkerFailure::terminal(
                "agent_runtime_receipt_invalid",
                "prepared resource transfer returned invalid evidence",
            )),
            Err(error) => Some(adapter_failure(error)),
        };
        if let Some(failure) = failure {
            return self
                .handle_context_failure(context, agent, failure, now + started.elapsed())
                .await
                .map(|()| None);
        }
        timing.completed("prepared_resources_replay");
        let result = self
            .retry_startup_publication(
                agent,
                &context.sandbox,
                now + started.elapsed(),
                |mut agent, at| {
                    let evidence = evidence.clone();
                    async move {
                        let revision = agent.revision;
                        let fence = claimed_fence(&agent, &self.config.holder)?;
                        let stamp = rfc3339_at(at);
                        for item in evidence {
                            // These intermediate steps exist only in this atomic mutation.
                            agent.work.step = item.step;
                            record_receipt(&mut agent, item, &stamp)?;
                        }
                        agent
                            .work
                            .advance(
                                &self.config.holder,
                                fence,
                                AgentWorkStep::OpenConversation,
                                stamp.clone(),
                            )
                            .map_err(|_| SandboxStoreError::Conflict)?;
                        agent.updated_at = stamp.clone();
                        agent.revision =
                            revision.checked_add(1).ok_or(SandboxStoreError::Conflict)?;
                        bump_log_sequence(&mut agent, 2)?;
                        self.dependencies
                            .store
                            .commit_agent_work(AgentWorkMutation {
                                expected_agent_revision: revision,
                                holder: self.config.holder.clone(),
                                fence,
                                agent: agent.clone(),
                                worktree: None,
                                appended_at: stamp,
                                sandbox_event: None,
                                agent_logs: vec![
                                    AgentLogKind::WorkStepCompleted {
                                        step: AgentWorkStep::AddWorktree,
                                    },
                                    AgentLogKind::WorkStepCompleted {
                                        step: AgentWorkStep::MaterializeHome,
                                    },
                                ],
                            })
                            .await?;
                        Ok(Some(agent))
                    }
                },
            )
            .await;
        timing.completed("prepared_replay_publication");
        result
    }

    #[cfg(test)]
    async fn prepare_replay_pair(
        &self,
        agent: Agent,
        context: &AgentContext,
        evidence: &[RequestEvidence; 2],
        now: SystemTime,
    ) -> Result<Agent, SandboxStoreError> {
        self.retry_startup_publication(agent, &context.sandbox, now, |mut agent, at| {
            let debts: Vec<_> = evidence
                .iter()
                .map(|item| AgentCleanupDebt {
                    step: item.step,
                    operation_id: item.operation_id.clone(),
                    request_sha256: item.request_sha256.clone(),
                })
                .collect();
            async move {
                if agent.work.cleanup_debt == debts {
                    return Ok(agent);
                }
                if !agent.work.cleanup_debt.is_empty() || !agent.work.receipts.is_empty() {
                    return Err(SandboxStoreError::Conflict);
                }
                let revision = agent.revision;
                let fence = claimed_fence(&agent, &self.config.holder)?;
                agent.work.cleanup_debt = debts;
                agent.updated_at = rfc3339_at(at);
                agent.revision = revision.checked_add(1).ok_or(SandboxStoreError::Conflict)?;
                self.dependencies
                    .store
                    .commit_agent_work(AgentWorkMutation {
                        expected_agent_revision: revision,
                        holder: self.config.holder.clone(),
                        fence,
                        agent: agent.clone(),
                        worktree: None,
                        appended_at: rfc3339_at(at),
                        sandbox_event: None,
                        agent_logs: Vec::new(),
                    })
                    .await?;
                Ok(agent)
            }
        })
        .await
    }
    #[cfg(test)]
    fn prepared_fixture_request(
        &self,
        agent: &Agent,
        context: &AgentContext,
    ) -> Result<PrepareAgentResourcesRequest, SandboxStoreError> {
        use layer3_adapter::{
            codex::{render_open_agent_plan, CodexConfig},
            wire::v4::{
                CredentialPlan, MutationProvenance, PrepareAgentResourcesPayload, WorktreeTarget,
            },
            AgentHomeRequest, ConversationId, RuntimeCredential,
        };

        let layer2_core::sandbox::AgentOrigin::Lifecycle { operation_id } = &agent.origin else {
            return Err(SandboxStoreError::Conflict);
        };
        let fence = claimed_fence(agent, &self.config.holder)?;
        // The fixture seeds the retained runtime under the first fence.
        let originating_fence = 1;
        let key = layer2_core::DeterministicKeyTree::new(
            agent.id.as_str(),
            operation_id,
            originating_fence,
        )
        .supervisor_operation_key("prepare_agent_resources");
        let home = AgentHomeRequest::new(
            key.as_str(),
            runtime_options(agent, &context.sandbox, &context.worktree),
            agent.profile.content.system_prompt.clone(),
            vec![],
        );
        let open = render_open_agent_plan(
            &home,
            WorktreeTarget {
                workspace: context.workspace.name.clone(),
                name: context.worktree.name.clone(),
            },
            context.worktree.base_commit.clone(),
            &CodexConfig::default(),
        )
        .map_err(|_| SandboxStoreError::Conflict)?;
        let conversation = agent
            .work
            .warm_conversation_id
            .as_deref()
            .ok_or(SandboxStoreError::Conflict)?;
        let binding = context
            .sandbox
            .runtime
            .as_ref()
            .filter(|binding| binding.runtime_id == context.runtime.as_str())
            .ok_or(SandboxStoreError::Conflict)?;
        let home = context
            .sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .ok_or(SandboxStoreError::Conflict)?;
        let runtime = layer3_adapter::wire::v4::RuntimeIdentity {
            sandbox_id: context.sandbox.id.to_string(),
            generation: binding
                .provision_generation
                .ok_or(SandboxStoreError::Conflict)?,
            home_identity: home.identity().map_err(|_| SandboxStoreError::Conflict)?,
            boot_id: binding.boot_id.clone().ok_or(SandboxStoreError::Conflict)?,
        };
        Ok(PrepareAgentResourcesRequest::new_v4(
            fence,
            PrepareAgentResourcesPayload {
                rt_op_id: key.to_string(),
                // The fixture uses this same plan to bootstrap the exact retained runtime.
                credential: CredentialPlan {
                    value: RuntimeCredential::new("opaque-sandbox-key"),
                    custody_generation: Some(3),
                    github_route: None,
                },
                resources: open.resources,
                conversation_id: ConversationId::new(conversation),
                launch: open.launch,
            },
            MutationProvenance {
                originating_fence,
                runtime,
                workspace_id: Some(context.workspace.id.to_string()),
            },
        ))
    }
}

#[cfg(test)]
fn same_prepared_open(completed: &Agent, claimed: &Agent) -> bool {
    if completed.work.step != AgentWorkStep::OpenConversation
        || completed.work.lease.is_some()
        || claimed.work.lease.as_ref().map(|lease| lease.fence) != Some(completed.work.next_fence)
        || completed.work.next_fence.checked_add(1) != Some(claimed.work.next_fence)
    {
        return false;
    }
    let mut normalized = claimed.clone();
    normalized.work.lease = None;
    normalized.work.next_fence = completed.work.next_fence;
    super::startup_publication::only_startup_metadata_changed(completed, &normalized)
}

#[cfg(test)]
#[path = "prepared_claim_tests.rs"]
mod claim_tests;
