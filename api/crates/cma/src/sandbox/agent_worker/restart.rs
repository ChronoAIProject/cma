//! Reopen a retained conversation under its admitted runtime and current work lease.
#[cfg(test)]
use super::support::{claimed_fence, PublicationParents, WorkerFailure};
use super::{
    restart_teardown::runtime_identity,
    support::{runtime_options, AgentContext},
    AgentWorker,
};
use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
#[cfg(test)]
use crate::sandbox::worker::lifecycle::reopen_output;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{
    store::{AgentRestartSource, AgentRuntimeLineage, SandboxStoreError},
    Agent, SandboxStatus, WorkspaceStatus, WorktreeStatus,
};
#[cfg(test)]
use layer2_core::{
    rfc3339_at,
    sandbox::store::{
        owner_restart_ready, AgentReopenGuard, AgentRestartDispatch, AgentWorkPublication,
        OwnerRestartOutputFence, SandboxMutationGuard,
    },
    seconds_from_rfc3339,
};
use layer3_adapter::codex::render_launch;
use layer3_adapter::hosted::{with_hosted_attachment_identity, HostedAttachmentIdentity};
use layer3_adapter::wire::v4::{
    AgentProcessPlan, MutationProvenance, ReopenAgent, RestartAgentPayload, RestartAgentRequest,
};
use layer3_adapter::wire::FencedRequest;
#[cfg(test)]
use layer3_adapter::AgentProcessAction;
use layer3_adapter::{
    AdapterError, AgentOpenRequest, ConversationChannel, ConversationId, ConversationUpdate,
};
use std::time::{Duration, SystemTime};

impl AgentWorker {
    #[cfg(test)]
    pub(super) async fn restart_conversation(
        &self,
        agent: Agent,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let started = tokio::time::Instant::now();
        let context = match self.context(&agent).await {
            Ok(context) => context,
            Err(_) => return self.retry_restart(agent, now + started.elapsed()).await,
        };
        let work = self.dependencies.store.agent_restart_work(&agent).await?;
        let acceptance = work.acceptance.clone();
        let restart_lease = work.lease.clone();
        let source = acceptance
            .source
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        if !self.runtime_is_pinned(&context, &source.stop.runtime).await {
            return self.retry_restart(agent, now + started.elapsed()).await;
        }

        let open = match &work.dispatched_open {
            Some(open) => open.clone(),
            None => AgentOpenRequest::new(
                AgentProcessAction::Open
                    .operation_id(agent.id.as_str(), acceptance.next_incarnation),
                runtime_options(&agent, &context.sandbox, &context.worktree),
                Some(source.conversation_id.clone()),
            ),
        };
        let claimed = self
            .dependencies
            .store
            .prepare_agent_restart_dispatch(AgentRestartDispatch {
                claimed: agent,
                work,
                open: open.clone(),
                dispatched_at: rfc3339_at(now + started.elapsed()),
            })
            .await?;

        let fence = claimed_fence(&claimed, &self.config.holder)?;
        let lease = claimed
            .work
            .lease
            .clone()
            .ok_or(SandboxStoreError::Conflict)?;
        let expires = seconds_from_rfc3339(&lease.expires_at).ok_or(SandboxStoreError::Conflict)?;
        let remaining =
            restart_time_remaining(&acceptance.accepted_at, expires, now + started.elapsed())?;

        let runtime_generation = claimed
            .conversation
            .runtime_generation
            .and_then(|prior| prior.checked_add(1))
            .ok_or(SandboxStoreError::Conflict)?;
        let guard = AgentReopenGuard {
            sandbox: SandboxMutationGuard::capture(&context.sandbox),
            agent_fence: claimed.work.next_fence,
            native_conversation_id: source.conversation_id.clone(),
            runtime_generation,
            owner_restart: Some(OwnerRestartOutputFence {
                agent_id: claimed.id.clone(),
                restart_operation: acceptance.operation_id.clone(),
                open_operation: open.operation_id.clone(),
                open_request_sha256: open.request_sha256.clone(),
                lease: lease.clone(),
            }),
        };
        let (updates, mut receiver) = tokio::sync::mpsc::channel(256);
        let request = restart_request(&claimed, source, &restart_lease, &open)
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let handshake = self.restart_and_attach(&claimed, &context, &request, &open, updates);
        let timeout = self.config.open_timeout.min(remaining);
        let channel = tokio::time::timeout(
            timeout,
            reopen_output::drain(
                handshake,
                &mut receiver,
                self.dependencies.updates.as_ref(),
                &claimed.id,
                &guard,
                true,
            ),
        )
        .await;
        // The output recorder can advance the Agent revision while retaining this lease.
        let current = self
            .dependencies
            .store
            .get_agent(&claimed.id)
            .await?
            .ok_or(SandboxStoreError::NotFound)?;
        if current.work.lease.as_ref() != Some(&lease) {
            return Err(SandboxStoreError::Conflict);
        }
        let Ok(Ok((_, channel))) = channel else {
            return self.retry_restart(current, now + started.elapsed()).await;
        };
        let opened = self.dependencies.store.agent_restart_work(&current).await?;
        if opened.lease != restart_lease
            || opened.acceptance != acceptance
            || opened.dispatched_open.as_ref() != Some(&open)
            || !self.runtime_is_pinned(&context, &source.stop.runtime).await
        {
            return self.retry_restart(current, now + started.elapsed()).await;
        }
        let attachment = match self.attach(
            &current,
            guard.native_conversation_id,
            runtime_generation,
            channel.input,
            receiver,
        ) {
            Ok(attachment) => attachment,
            Err(_) => return self.retry_restart(current, now + started.elapsed()).await,
        };
        // The native Open and retained output are already confirmed. Rebuild
        // only the Ready publication if compatible parent revisions moved.
        let parents = PublicationParents {
            sandbox: context.sandbox,
            workspace: context.workspace,
            worktree: context.worktree,
        };
        match self
            .try_publish_lifecycle_work(
                current.clone(),
                Some(parents),
                now + started.elapsed(),
                |agent, at, parents| async move {
                    let proposal =
                        owner_restart_ready(&agent, &self.config.holder, fence, rfc3339_at(at))?;
                    self.commit_lifecycle_publication(proposal, parents).await
                },
            )
            .await
        {
            Ok(AgentWorkPublication::Published) => {
                if self
                    .dependencies
                    .registry
                    .publish_and_activate(&attachment)
                    .is_err()
                {
                    self.dependencies
                        .registry
                        .recover_lost_publication(&attachment)
                        .await;
                }
                Ok(())
            }
            Ok(AgentWorkPublication::KnownAborted) => {
                self.dependencies.registry.rollback(&attachment);
                self.retry_restart(current, now + started.elapsed()).await
            }
            Err(error) => {
                self.dependencies.registry.rollback(&attachment);
                Err(error)
            }
        }
    }

    async fn restart_and_attach(
        &self,
        agent: &Agent,
        context: &AgentContext,
        request: &RestartAgentRequest,
        open: &AgentOpenRequest,
        updates: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> Result<(DurableAgentControlReceipt, ConversationChannel), AdapterError> {
        let adapter = &self.dependencies.adapter;
        let reply = adapter.restart_agent(&context.runtime, request).await?;
        let evidence = DurableAgentControlReceipt::restart(request, reply)?;
        let DurableAgentControlReceipt::Restart {
            provenance,
            response,
        } = &evidence
        else {
            return Err(AdapterError::Rejected(
                "expected Restart acknowledgement".into(),
            ));
        };
        let conversation: &str = response.receipt.reopened.conversation_id.0.as_ref();
        let identity = HostedAttachmentIdentity {
            runtime: context.runtime.clone(),
            slot: response.receipt.reopened.agent_id.clone(),
            authority_fence: response.authority_fence,
            boot_id: provenance.runtime.boot_id.clone(),
            rt_op_id: response.receipt.rt_op_id.clone(),
            conversation_id: response.receipt.reopened.conversation_id.clone(),
            stream_id: None,
        };
        let channel = with_hosted_attachment_identity(
            identity,
            adapter.reconnect_agent(
                &context.runtime,
                request.authority_fence,
                open,
                conversation,
                updates,
            ),
        )
        .await?;
        if channel.conversation_id.as_deref() != Some(conversation) {
            return Err(AdapterError::Rejected(
                "attached Restart conversation changed".into(),
            ));
        }
        if let Some(settings) = &agent.conversation.settings {
            channel.input.send(settings.runtime_input()).await?;
        }
        Ok((evidence, channel))
    }

    async fn runtime_is_pinned(&self, context: &AgentContext, pin: &AgentRuntimeLineage) -> bool {
        context.sandbox.status == SandboxStatus::Active
            && context.sandbox.lifecycle.operation.is_none()
            && context.workspace.status == WorkspaceStatus::Ready
            && context.worktree.status == WorktreeStatus::Ready
            && self
                .dependencies
                .adapter
                .runtime_status(&context.runtime)
                .await
                .and_then(|status| status.ready_process_identity())
                .is_ok_and(|identity| identity == runtime_identity(pin))
    }

    #[cfg(test)]
    async fn retry_restart(&self, agent: Agent, now: SystemTime) -> Result<(), SandboxStoreError> {
        self.handle_failure(
            agent,
            WorkerFailure::retryable(
                "agent_restart_pending",
                "the admitted Agent restart is awaiting exact runtime confirmation",
            ),
            now,
        )
        .await
    }
}

fn restart_request(
    agent: &Agent,
    source: &AgentRestartSource,
    lease: &ActiveOpLease,
    attachment: &AgentOpenRequest,
) -> Result<RestartAgentRequest, AdapterError> {
    let originating_fence = lease.originating_fence();
    if lease.op_kind != MajorOpKind::RestartAgent
        || lease.phase != OpExecPhase::Executing
        || originating_fence == 0
        || originating_fence > lease.op_fence
    {
        return Err(AdapterError::Rejected(
            "invalid admitted Agent Restart fence".into(),
        ));
    }
    let launch = render_launch(attachment)?;
    Ok(FencedRequest::new_v4(
        lease.op_fence,
        RestartAgentPayload {
            rt_op_id: lease
                .effect_keys(agent.id.as_str())
                .supervisor_operation_key("restart_agent")
                .to_string(),
            agent: ReopenAgent {
                agent_id: launch.agent_id,
                conversation_id: ConversationId::new(source.conversation_id.clone()),
                cwd: launch.cwd,
                home: launch.home,
                launch: AgentProcessPlan {
                    program: launch.program,
                    args: launch.args,
                    env: launch.env,
                },
            },
        },
        MutationProvenance {
            originating_fence,
            runtime: runtime_identity(&source.stop.runtime),
            workspace_id: Some(agent.workspace_id.to_string()),
        },
    ))
}

#[cfg(test)]
fn restart_time_remaining(
    accepted_at: &str,
    lease_expires_at: u64,
    now: SystemTime,
) -> Result<Duration, SandboxStoreError> {
    let deadline = seconds_from_rfc3339(accepted_at)
        .and_then(|accepted| {
            accepted.checked_add(MajorOpKind::RestartAgent.hard_deadline().as_secs())
        })
        .ok_or(SandboxStoreError::Conflict)?;
    let cutoff = deadline.min(lease_expires_at);
    SystemTime::UNIX_EPOCH
        .checked_add(Duration::from_secs(cutoff))
        .and_then(|cutoff| cutoff.duration_since(now).ok())
        .filter(|remaining| !remaining.is_zero())
        .ok_or(SandboxStoreError::Conflict)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_retry_cannot_extend_the_original_deadline() {
        let accepted = "2026-01-01T00:00:00Z";
        let seconds = seconds_from_rfc3339(accepted).unwrap();
        let start = SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
        let now = start + Duration::from_millis(44_750);
        assert_eq!(
            restart_time_remaining(accepted, seconds + 90, now).unwrap(),
            Duration::from_millis(250),
        );
        assert!(
            restart_time_remaining(accepted, seconds + 90, start + Duration::from_secs(45))
                .is_err()
        );
        assert_eq!(
            restart_time_remaining(accepted, seconds + 40, start + Duration::from_secs(39))
                .unwrap(),
            Duration::from_secs(1),
        );
    }
}

impl AgentWorker {
    pub(super) async fn run_scoped_restart(
        &self,
        store: &crate::store::MongoSandboxStore,
        agent: &Agent,
        lease: &ActiveOpLease,
    ) -> Result<crate::sandbox::worker::fenced_timeout::Outcome, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::{Outcome, RollbackCause};
        use cma_am_mongo_primitives::guarded::TransitionOutcome;

        let source = store.scoped_restart_source(agent, lease).await?;
        let context = self
            .context(agent)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let key = lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("restart_agent");
        let open = AgentOpenRequest::new(
            key.as_str(),
            runtime_options(agent, &context.sandbox, &context.worktree),
            Some(source.conversation_id.clone()),
        );
        let request = restart_request(agent, &source, lease, &open)
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let Some(dispatch) = store
            .pin_scoped_restart_dispatch(agent, lease, request, open)
            .await?
        else {
            return Ok(Outcome::Superseded);
        };
        let request = dispatch.request();
        let now_ms = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
            .ok_or(SandboxStoreError::Conflict)?;
        let remaining = lease
            .deadline_at_ms
            .min(lease.lease_until_ms)
            .saturating_sub(now_ms);
        let timeout = Duration::from_millis(u64::try_from(remaining).unwrap_or_default())
            .min(self.config.open_timeout);
        let (updates, receiver) = tokio::sync::mpsc::channel(256);
        if timeout.is_zero() {
            return Ok(Outcome::AwaitingQuiescence);
        }
        let effect = async {
            if !self.runtime_is_pinned(&context, &source.stop.runtime).await {
                return Err(AdapterError::Unavailable(
                    "retained Restart receiver is unavailable".into(),
                ));
            }
            self.restart_and_attach(agent, &context, &request, &dispatch.attachment, updates)
                .await
        };
        let (acknowledgement, channel) = match tokio::time::timeout(timeout, effect).await {
            Ok(Ok(result)) => result,
            Ok(Err(AdapterError::StaleFence { .. })) => return Ok(Outcome::StaleFence),
            Ok(Err(AdapterError::AccessRevoked)) => return Ok(Outcome::Superseded),
            _ => return Ok(Outcome::RetryScheduled),
        };
        let generation = agent
            .conversation
            .runtime_generation
            .ok_or(SandboxStoreError::Conflict)?;
        let offered =
            super::support::runtime_capabilities(self.dependencies.adapter.capabilities());
        if offered.require(agent.capabilities.iter()).is_err() {
            return Ok(
                match store
                    .reserve_scoped_restart_rollback(
                        agent,
                        lease,
                        Some(RollbackCause::EffectRefused),
                    )
                    .await?
                {
                    TransitionOutcome::Applied => Outcome::AwaitingQuiescence,
                    TransitionOutcome::StaleFence => Outcome::StaleFence,
                    TransitionOutcome::Superseded => Outcome::Superseded,
                },
            );
        }
        let attachment = self
            .dependencies
            .registry
            .attach(
                agent.id.clone(),
                source.conversation_id,
                generation,
                lease.op_fence,
                agent.capabilities.clone(),
                channel.input,
                receiver,
                self.dependencies.updates.clone(),
            )
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let state = store
            .publish_scoped_restart_ready(
                agent,
                lease,
                &dispatch,
                &acknowledgement,
                &layer2_core::now_rfc3339(),
            )
            .await;
        let outcome = match state {
            Ok(TransitionOutcome::Applied) => {
                if self
                    .dependencies
                    .registry
                    .publish_and_activate(&attachment)
                    .is_err()
                {
                    self.dependencies
                        .registry
                        .recover_lost_publication(&attachment)
                        .await;
                }
                return Ok(Outcome::Published);
            }
            Ok(TransitionOutcome::StaleFence) => Ok(Outcome::StaleFence),
            Ok(TransitionOutcome::Superseded) => Ok(Outcome::Superseded),
            Err(error) => Err(error),
        };
        self.dependencies.registry.rollback(&attachment);
        outcome
    }
}
