//! Reopen a retained conversation under its admitted runtime and current work lease.
use super::{
    restart_teardown::runtime_identity,
    support::{runtime_options, AgentContext},
    AgentWorker,
};
use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{
    store::{AgentRestartSource, AgentRuntimeLineage, SandboxStoreError},
    Agent, SandboxStatus, WorkspaceStatus, WorktreeStatus,
};
use layer3_adapter::codex::render_launch;
use layer3_adapter::hosted::{
    with_hosted_attachment_identity, with_numbered_access_tool_request, HostedAttachmentIdentity,
};
use layer3_adapter::wire::v4::{
    AgentProcessPlan, MutationProvenance, ReopenAgent, RestartAgentPayload, RestartAgentRequest,
};
use layer3_adapter::wire::FencedRequest;
use layer3_adapter::{
    AdapterError, AgentOpenRequest, ConversationChannel, ConversationId, ConversationUpdate,
};
use std::time::{Duration, SystemTime};

impl AgentWorker {
    async fn restart_and_attach(
        &self,
        agent: &Agent,
        context: &AgentContext,
        request: &RestartAgentRequest,
        open: &AgentOpenRequest,
        stream_id: Option<uuid::Uuid>,
        updates: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> Result<(DurableAgentControlReceipt, ConversationChannel), AdapterError> {
        let adapter = &self.dependencies.adapter;
        let reply = with_numbered_access_tool_request(
            open.clone(),
            adapter.restart_agent(&context.runtime, request),
        )
        .await?;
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
            stream_id,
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
            && context.sandbox.in_flight_operation().is_none()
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

fn restart_time_remaining(lease: &ActiveOpLease, now_ms: i64) -> Duration {
    let cutoff = lease.deadline_at_ms.min(lease.lease_until_ms);
    let remaining = cutoff.saturating_sub(now_ms);
    Duration::from_millis(u64::try_from(remaining).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_retry_cannot_extend_the_original_deadline() {
        let mut lease = ActiveOpLease::successor(
            None,
            "restart".into(),
            MajorOpKind::RestartAgent,
            "worker".into(),
            0,
        )
        .unwrap();
        lease.lease_until_ms = 90_000;
        assert_eq!(
            restart_time_remaining(&lease, 44_750),
            Duration::from_millis(250)
        );
        assert!(restart_time_remaining(&lease, 45_000).is_zero());
        lease.lease_until_ms = 40_000;
        assert_eq!(
            restart_time_remaining(&lease, 39_000),
            Duration::from_secs(1)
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
        let timeout = restart_time_remaining(lease, now_ms).min(self.config.open_timeout);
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
            self.restart_and_attach(
                agent,
                &context,
                &request,
                &dispatch.attachment,
                dispatch.stream_id,
                updates,
            )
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
            .and_then(|generation| generation.checked_add(1))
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
