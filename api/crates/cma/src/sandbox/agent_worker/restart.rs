//! Reopen a retained conversation under its admitted runtime and current work lease.
use super::{
    support::{runtime_options, AgentContext},
    AgentWorker,
};
use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
use crate::sandbox::worker::fenced_timeout::RESTART_AGENT_ROLLBACK_HEADROOM_MS;
use cma_operation_runner::receiver::startup_reconnect_conversation_matches;
use cma_operation_runner::fenced_timeout::{
    restart_agent::{
        follow_restart_activation, release_restart_ready, restart_provider_result,
        restart_timeout_reached, ReleasedRestart,
    },
    restart_agent_rules::{
        restart_custody, restart_generation, restart_ready_action, restart_runtime_matches,
        restart_timer, CustodyLoss, RestartCustodyAction, RestartProviderError, RestartProviderNext,
        RestartReadyAction, RestartReadyWrite, RestartRuntime, RestartTimer,
    },
};
use cma_sandbox_ops::agent_worker::{
    restart_request::restart_request,
    restart_rules::{restart_cutoff_ms, restart_parents_ready, restart_remaining_ms},
};
use layer2_core::agent_ownership::{LifecycleLeaseClaim, LifecycleResource, TrackedLifecycleLease};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::{
    store::{AgentRuntimeLineage, SandboxStoreError},
    Agent, SandboxStatus, WorkspaceStatus, WorktreeStatus,
};
use layer3_adapter::hosted::{
    with_hosted_attachment_identity, with_numbered_access_tool_request, HostedAttachmentIdentity,
};
use layer3_adapter::wire::v4::RestartAgentRequest;
use layer3_adapter::{AdapterError, AgentOpenRequest, ConversationChannel, ConversationUpdate};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

impl AgentWorker {
    pub(super) fn track_control_lease(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
    ) -> Result<Option<Arc<TrackedLifecycleLease>>, ()> {
        let Some(coordinator) = self.config.ownership.as_ref() else {
            return Ok(None);
        };
        coordinator
            .track_lifecycle_lease(LifecycleLeaseClaim {
                resource: LifecycleResource::Agent,
                resource_id: agent.id.as_str().to_owned(),
                status: agent.status.as_str().to_owned(),
                lease: lease.clone(),
            })
            .map(Some)
            .map_err(|_| ())
    }

    // formal: blocked — Attach to the acknowledged restart with the confirmed Agent settings.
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
        let mut retained_settings = super::startup_support::retained_attachment_settings(agent);
        retained_settings.reopened_before_attach = true;
        retained_settings.restart_instructions = agent
            .conversation
            .settings
            .as_ref()
            .and_then(|settings| settings.system_prompt.clone());
        let channel = with_hosted_attachment_identity(
            identity,
            adapter.reconnect_agent(
                &context.runtime,
                request.authority_fence,
                open,
                retained_settings,
                conversation,
                updates,
            ),
        )
        .await?;
        if !startup_reconnect_conversation_matches(conversation, channel.conversation_id.as_deref()) {
            return Err(AdapterError::Rejected(
                "attached Restart conversation changed".into(),
            ));
        }
        Ok((evidence, channel))
    }

    async fn runtime_is_pinned(&self, context: &AgentContext, pin: &AgentRuntimeLineage) -> bool {
        if !restart_parents_ready(
            context.sandbox.status == SandboxStatus::Active,
            context.sandbox.in_flight_operation().is_some(),
            context.workspace.status == WorkspaceStatus::Ready,
            context.worktree.status == WorktreeStatus::Ready,
        ) {
            return false;
        }
        let status = match context.runtime_status.as_ref() {
            Some(status) => status.ready_process_identity().map_err(Into::into),
            None => self
                .dependencies
                .adapter
                .runtime_status(&context.runtime)
                .await
                .and_then(|status| status.ready_process_identity().map_err(Into::into)),
        };
        restart_runtime_matches(
            RestartRuntime {
                sandbox: pin.sandbox_id.as_str(),
                generation: pin.generation,
                home: &pin.home_identity,
                boot: &pin.boot_id,
            },
            status.as_ref().ok().map(|identity| RestartRuntime {
                sandbox: &identity.sandbox_id,
                generation: identity.generation,
                home: &identity.home_identity,
                boot: &identity.boot_id,
            }),
        )
    }
}

fn current_time_ms() -> Result<i64, SandboxStoreError> {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .ok_or(SandboxStoreError::Conflict)
}

// Use the latest confirmed expiry for each transaction's local time budget.
// The store still checks the exact fence, phase and absolute deadline.
pub(super) fn confirmed_control_lease(
    tracked: Option<&TrackedLifecycleLease>,
    original: &ActiveOpLease,
) -> Result<ActiveOpLease, SandboxStoreError> {
    let Some(tracked) = tracked else {
        return Ok(original.clone());
    };
    tracked
        .subscribe()
        .borrow()
        .as_ref()
        .filter(|claim| claim.lease.renews(original))
        .map(|claim| claim.lease.clone())
        .ok_or(SandboxStoreError::Conflict)
}

fn restart_execution_cutoff_ms(lease: &ActiveOpLease) -> i64 {
    restart_cutoff_ms(lease.deadline_at_ms, RESTART_AGENT_ROLLBACK_HEADROOM_MS)
}

pub(super) async fn wait_for_control_custody_loss(
    tracked: Option<&TrackedLifecycleLease>,
    lease: &ActiveOpLease,
    clock: &(dyn Fn() -> i64 + Sync),
) -> CustodyLoss {
    let Some(tracked) = tracked else {
        let remaining = lease.lease_until_ms.saturating_sub(clock());
        if remaining > 0 {
            tokio::time::sleep(Duration::from_millis(remaining as u64)).await;
        }
        return CustodyLoss::Expired;
    };
    let mut watch = tracked.subscribe();
    loop {
        let Some(expires_at) = watch
            .borrow_and_update()
            .as_ref()
            .map(|claim| claim.lease.lease_until_ms)
        else {
            return CustodyLoss::Withdrawn;
        };
        let remaining = expires_at.saturating_sub(clock());
        if remaining <= 0 {
            return CustodyLoss::Expired;
        }
        tokio::select! {
            changed = watch.changed() => {
                if changed.is_err() {
                    return CustodyLoss::Withdrawn;
                }
            }
            () = tokio::time::sleep(Duration::from_millis(remaining as u64)) => {}
        }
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

        // Loading the source, inspecting the runtime and pinning the dispatch
        // all consume the same worker lease as the restart itself.
        let tracked_lease = match self.track_control_lease(agent, lease) {
            Ok(tracked) => tracked,
            Err(()) => return Ok(Outcome::StaleFence),
        };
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
        let rollback_inline = async |cause, tracked: Option<Arc<TrackedLifecycleLease>>| {
            let current = confirmed_control_lease(tracked.as_deref(), lease)?;
            drop(tracked);
            self.reserve_and_run_restart_rollback(
                store,
                agent,
                &current,
                cause,
                Some((&context, &source)),
            )
            .await
        };
        let cutoff_ms = restart_execution_cutoff_ms(lease);
        let dispatch_lease = confirmed_control_lease(tracked_lease.as_deref(), lease)?;
        let Some(dispatch) = store
            .pin_scoped_restart_dispatch(agent, &dispatch_lease, request, open)
            .await?
        else {
            if current_time_ms()? >= cutoff_ms {
                return rollback_inline(RollbackCause::Deadline, tracked_lease).await;
            }
            return Ok(Outcome::Superseded);
        };
        let request = dispatch.request();
        let now_ms = current_time_ms()?;
        if now_ms >= cutoff_ms {
            return rollback_inline(RollbackCause::Deadline, tracked_lease).await;
        }
        let timer = restart_timer(
            restart_remaining_ms(cutoff_ms, now_ms),
            self.config.open_timeout.as_nanos(),
        );
        let deadline_timeout = match timer {
            RestartTimer::ExecutionCutoff { remaining_ms } => Duration::from_millis(remaining_ms),
            RestartTimer::OpenTimeout => self.config.open_timeout,
        };
        let (updates, receiver) = tokio::sync::mpsc::channel(256);
        let effect = async {
            if !self.runtime_is_pinned(&context, source.runtime()).await {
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
        let wall_clock = || current_time_ms().unwrap_or(i64::MAX);
        let (acknowledgement, channel) = tokio::select! {
            biased;
            () = tokio::time::sleep(deadline_timeout) => {
                let reached_deadline = restart_timeout_reached(timer, cutoff_ms, current_time_ms)?;
                tracing::warn!(
                    agent_id = %agent.id,
                    operation_id = %lease.op_id,
                    op_fence = lease.op_fence,
                    reached_deadline,
                    "RestartAgent attempt timed out"
                );
                if reached_deadline {
                    return rollback_inline(RollbackCause::Deadline, tracked_lease).await;
                }
                return Ok(Outcome::RetryScheduled);
            }
            custody = wait_for_control_custody_loss(tracked_lease.as_deref(), lease, &wall_clock) => {
                let action = restart_custody(custody, current_time_ms()?, cutoff_ms);
                let (outcome, withdrawn) = match action {
                    RestartCustodyAction::Rollback => {
                        tracing::warn!(
                            agent_id = %agent.id,
                            operation_id = %lease.op_id,
                            op_fence = lease.op_fence,
                            "RestartAgent custody ended at deadline; rolling back inline"
                        );
                        return rollback_inline(RollbackCause::Deadline, tracked_lease).await;
                    }
                    RestartCustodyAction::StaleFence => (Outcome::StaleFence, true),
                    RestartCustodyAction::Retry => (Outcome::RetryScheduled, false),
                };
                tracing::warn!(
                    agent_id = %agent.id,
                    operation_id = %lease.op_id,
                    op_fence = lease.op_fence,
                    withdrawn,
                    "RestartAgent worker lease lost before deadline"
                );
                return Ok(outcome);
            }
            result = effect => {
                let observed = result.map_err(|error| match error {
                    AdapterError::StaleFence { .. } => RestartProviderError::StaleFence,
                    AdapterError::AccessRevoked => RestartProviderError::AccessRevoked,
                    error => RestartProviderError::Other(error),
                });
                match restart_provider_result(observed, cutoff_ms, current_time_ms)? {
                    RestartProviderNext::Continue(result) => result,
                    RestartProviderNext::StaleFence => return Ok(Outcome::StaleFence),
                    RestartProviderNext::Superseded => return Ok(Outcome::Superseded),
                    RestartProviderNext::Failure(failure) => {
                        let reached_deadline = failure.reached_cutoff;
                        tracing::warn!(
                            agent_id = %agent.id,
                            operation_id = %lease.op_id,
                            op_fence = lease.op_fence,
                            reached_deadline,
                            error = %failure.error,
                            "RestartAgent effect failed"
                        );
                        if reached_deadline {
                            return rollback_inline(RollbackCause::Deadline, tracked_lease).await;
                        }
                        return Ok(Outcome::RetryScheduled);
                    }
                }
            },
        };
        let generation = restart_generation(agent.conversation.runtime_generation)
            .ok_or(SandboxStoreError::Conflict)?;
        let offered =
            super::support::runtime_capabilities(self.dependencies.adapter.capabilities());
        if offered.require(agent.capabilities.iter()).is_err() {
            return rollback_inline(RollbackCause::EffectRefused, tracked_lease).await;
        }
        let ready_lease = confirmed_control_lease(tracked_lease.as_deref(), lease)?;
        let restored_choices = channel.input.restored_choices();
        let attachment = self
            .dependencies
            .registry
            .attach(
                agent.id.clone(),
                source.conversation_id.clone(),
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
                &ready_lease,
                &dispatch,
                &acknowledgement,
                &layer2_core::now_rfc3339(),
            )
            .await;
        let observed = state.map(|transition| match transition {
            TransitionOutcome::Applied => RestartReadyWrite::Applied,
            TransitionOutcome::StaleFence => RestartReadyWrite::StaleFence,
            TransitionOutcome::Superseded => RestartReadyWrite::Superseded,
        });
        match restart_ready_action(observed) {
            RestartReadyAction::Activate => {
                let activated = self.dependencies.registry.publish_and_activate(&attachment);
                follow_restart_activation(
                    activated,
                    || self.dependencies.registry.recover_lost_publication(&attachment),
                    || store.record_restart_choices(agent, &dispatch, lease.op_fence, restored_choices),
                )
                .await;
                Ok(Outcome::Published)
            }
            RestartReadyAction::Release(pending) => {
                match release_restart_ready(
                    pending,
                    cutoff_ms,
                    || self.dependencies.registry.rollback(&attachment),
                    current_time_ms,
                )? {
                    ReleasedRestart::StaleFence => Ok(Outcome::StaleFence),
                    ReleasedRestart::Superseded => Ok(Outcome::Superseded),
                    ReleasedRestart::RollbackAtCutoff => {
                        rollback_inline(RollbackCause::Deadline, tracked_lease).await
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::sandbox::lifecycle::MajorOpKind;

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
        let cutoff = restart_execution_cutoff_ms(&lease);
        assert_eq!(cutoff, 45_000 - RESTART_AGENT_ROLLBACK_HEADROOM_MS);
        assert_eq!(restart_remaining_ms(cutoff, cutoff - 250), 250);
        assert_eq!(restart_remaining_ms(cutoff, cutoff), 0);
    }

    #[tokio::test]
    async fn restart_custody_wait_expires_when_untracked() {
        let mut lease = ActiveOpLease::successor(
            None,
            "restart".into(),
            MajorOpKind::RestartAgent,
            "worker".into(),
            0,
        )
        .unwrap();
        lease.lease_until_ms = 5_000;
        let loss = wait_for_control_custody_loss(None, &lease, &|| 5_000).await;
        assert_eq!(loss, CustodyLoss::Expired);
    }
}
