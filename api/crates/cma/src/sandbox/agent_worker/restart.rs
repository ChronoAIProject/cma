//! Reopen a retained conversation under its admitted runtime and live renewed work lease.
use super::{
    restart_custody::{classify_store_error, RestartCustody},
    restart_outcomes::fallback_now_ms,
    restart_spans::{elapsed_ms, RestartTerminal, RestartTrace},
    restart_teardown::runtime_identity,
    support::{runtime_options, AgentContext},
    AgentWorker,
};
use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
use crate::sandbox::worker::fenced_timeout::{Outcome, RollbackCause};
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
#[cfg(test)]
use std::time::Duration;

impl AgentWorker {
    async fn restart_and_attach(
        &self,
        agent: &Agent,
        context: &AgentContext,
        request: &RestartAgentRequest,
        open: &AgentOpenRequest,
        stream_id: Option<uuid::Uuid>,
        updates: tokio::sync::mpsc::Sender<ConversationUpdate>,
        trace: &RestartTrace,
    ) -> Result<(DurableAgentControlReceipt, ConversationChannel), AdapterError> {
        let adapter = &self.dependencies.adapter;
        let rpc_started = tokio::time::Instant::now();
        let reply = with_numbered_access_tool_request(
            open.clone(),
            adapter.restart_agent(&context.runtime, request),
        )
        .await;
        let reply = match reply {
            Ok(reply) => {
                trace.phase_ok("restart_rpc", elapsed_ms(rpc_started));
                reply
            }
            Err(error) => {
                trace.phase_result("restart_rpc", elapsed_ms(rpc_started), "error", None);
                return Err(error);
            }
        };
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
        let attach_started = tokio::time::Instant::now();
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
        .await;
        let channel = match channel {
            Ok(channel) => {
                trace.phase_ok("reconnect_attach", elapsed_ms(attach_started));
                channel
            }
            Err(error) => {
                trace.phase_result(
                    "reconnect_attach",
                    elapsed_ms(attach_started),
                    "error",
                    None,
                );
                return Err(error);
            }
        };
        if channel.conversation_id.as_deref() != Some(conversation) {
            return Err(AdapterError::Rejected(
                "attached Restart conversation changed".into(),
            ));
        }
        if let Some(settings) = &agent.conversation.settings {
            let settings_started = tokio::time::Instant::now();
            let restored = channel.input.send(settings.runtime_input()).await;
            let outcome = if restored.is_ok() { "ok" } else { "error" };
            trace.phase_result(
                "settings_restore",
                elapsed_ms(settings_started),
                outcome,
                None,
            );
            restored?;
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
            runtime: runtime_identity(source.runtime()),
            workspace_id: Some(agent.workspace_id.to_string()),
        },
    ))
}

#[cfg(test)]
fn restart_time_remaining(lease: &ActiveOpLease, now_ms: i64) -> Duration {
    let cutoff = lease.deadline_at_ms.min(lease.lease_until_ms);
    let remaining = cutoff.saturating_sub(now_ms);
    Duration::from_millis(u64::try_from(remaining).unwrap_or_default())
}

impl AgentWorker {
    pub(super) async fn run_scoped_restart(
        &self,
        store: &crate::store::MongoSandboxStore,
        agent: &Agent,
        lease: &ActiveOpLease,
        owner_epoch: Option<u64>,
    ) -> Result<Outcome, SandboxStoreError> {
        let mut trace = RestartTrace::new(agent, lease, owner_epoch, "restart_agent");
        trace.phase_ok("attempt_start", 0);

        let snapshot_started = tokio::time::Instant::now();
        let Some((incumbent, server_now_ms)) =
            store.scoped_restart_custody_snapshot(agent, lease).await?
        else {
            trace.phase_result(
                "custody_snapshot",
                elapsed_ms(snapshot_started),
                "custody_lost",
                Some("custody_lost"),
            );
            trace.terminal(RestartTerminal {
                outcome: "cancelled",
                reason: "custody_lost",
                old_expiry_ms: lease.lease_until_ms,
                new_expiry_ms: lease.lease_until_ms,
                remaining_deadline_ms: lease.deadline_at_ms.saturating_sub(fallback_now_ms()),
                cancelled: true,
                next_wake_ms: None,
            });
            return Ok(Outcome::StaleFence);
        };
        trace.phase_ok("custody_snapshot", elapsed_ms(snapshot_started));
        if server_now_ms >= incumbent.deadline_at_ms {
            return self
                .reserve_restart_rollback(
                    store,
                    agent,
                    &incumbent,
                    RollbackCause::Deadline,
                    &trace,
                    incumbent.lease_until_ms,
                    server_now_ms,
                    true,
                    "deadline_exceeded",
                )
                .await;
        }
        let coordinator = self.config.ownership.as_ref().ok_or_else(|| {
            SandboxStoreError::Unavailable("Agent lifecycle ownership is unavailable".into())
        })?;
        let custody = match RestartCustody::register(
            coordinator,
            layer2_core::agent_ownership::execution_authority(),
            &agent.id,
            incumbent.clone(),
            server_now_ms,
            true,
        ) {
            Ok(custody) => custody,
            Err(reason) => {
                trace.terminal(RestartTerminal {
                    outcome: "cancelled",
                    reason,
                    old_expiry_ms: incumbent.lease_until_ms,
                    new_expiry_ms: incumbent.lease_until_ms,
                    remaining_deadline_ms: incumbent.deadline_at_ms.saturating_sub(server_now_ms),
                    cancelled: true,
                    next_wake_ms: None,
                });
                return Ok(if reason == "authority_revoked" {
                    Outcome::Superseded
                } else {
                    Outcome::StaleFence
                });
            }
        };

        let source_started = tokio::time::Instant::now();
        let source = store
            .scoped_restart_source(agent, &custody.latest_lease())
            .await?;
        trace.set_runtime(source.runtime().generation, &source.runtime().boot_id);
        trace.phase_ok("source_read", elapsed_ms(source_started));

        let inspect_started = tokio::time::Instant::now();
        let context = match self.context(agent).await {
            Ok(context) => {
                trace.phase_ok("runtime_inspection", elapsed_ms(inspect_started));
                context
            }
            Err(error) => {
                trace.phase_result(
                    "runtime_inspection",
                    elapsed_ms(inspect_started),
                    "error",
                    None,
                );
                if let Err(stop) = custody.verify_live() {
                    return self
                        .handle_custody_stop(store, agent, &custody, &trace, stop)
                        .await;
                }
                return Err(SandboxStoreError::Unavailable(error.to_string()));
            }
        };
        let live_lease = match custody.verify_live() {
            Ok(live) => live,
            Err(stop) => {
                return self
                    .handle_custody_stop(store, agent, &custody, &trace, stop)
                    .await
            }
        };
        let key = live_lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("restart_agent");
        let open = AgentOpenRequest::new(
            key.as_str(),
            runtime_options(agent, &context.sandbox, &context.worktree),
            Some(source.conversation_id.clone()),
        );
        let request = restart_request(agent, &source, &live_lease, &open)
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;

        let pin_started = tokio::time::Instant::now();
        let dispatch = match store
            .pin_scoped_restart_dispatch(agent, &live_lease, request, open)
            .await
        {
            Ok(Some(dispatch)) => {
                trace.phase_ok("dispatch_pin", elapsed_ms(pin_started));
                dispatch
            }
            Ok(None) => {
                trace.phase_result(
                    "dispatch_pin",
                    elapsed_ms(pin_started),
                    "superseded",
                    Some("dispatch_pin_superseded"),
                );
                trace.terminal(RestartTerminal {
                    outcome: "superseded",
                    reason: "dispatch_pin_superseded",
                    old_expiry_ms: custody.initial_expiry_ms(),
                    new_expiry_ms: custody.latest_lease().lease_until_ms,
                    remaining_deadline_ms: custody.remaining_deadline_ms(),
                    cancelled: false,
                    next_wake_ms: None,
                });
                return Ok(Outcome::Superseded);
            }
            Err(error) => {
                let (outcome, reason) = classify_store_error(&error);
                trace.phase_result(
                    "dispatch_pin",
                    elapsed_ms(pin_started),
                    outcome,
                    Some(reason),
                );
                trace.terminal(RestartTerminal {
                    outcome,
                    reason,
                    old_expiry_ms: custody.initial_expiry_ms(),
                    new_expiry_ms: custody.latest_lease().lease_until_ms,
                    remaining_deadline_ms: custody.remaining_deadline_ms(),
                    cancelled: false,
                    next_wake_ms: None,
                });
                return Err(error);
            }
        };
        let request = dispatch.request();
        let (updates, receiver) = tokio::sync::mpsc::channel(256);
        let effect = async {
            let pin_check_started = tokio::time::Instant::now();
            if !self.runtime_is_pinned(&context, source.runtime()).await {
                trace.phase_result(
                    "runtime_pin_check",
                    elapsed_ms(pin_check_started),
                    "unavailable",
                    Some("transport_unavailable"),
                );
                return Err(AdapterError::Unavailable(
                    "retained Restart receiver is unavailable".into(),
                ));
            }
            trace.phase_ok("runtime_pin_check", elapsed_ms(pin_check_started));
            self.restart_and_attach(
                agent,
                &context,
                &request,
                &dispatch.attachment,
                dispatch.stream_id,
                updates,
                &trace,
            )
            .await
        };
        let (acknowledgement, channel) = match custody
            .run_guarded(self.config.open_timeout, &trace, effect)
            .await
        {
            Ok(Ok(result)) => result,
            Err(stop) => {
                return self
                    .handle_custody_stop(store, agent, &custody, &trace, stop)
                    .await
            }
            Ok(Err(error)) => {
                return self
                    .handle_effect_error(store, agent, &custody, &trace, &error)
                    .await;
            }
        };

        let live_lease = match custody.verify_live() {
            Ok(live) => live,
            Err(stop) => {
                return self
                    .handle_custody_stop(store, agent, &custody, &trace, stop)
                    .await
            }
        };
        let generation = agent
            .conversation
            .runtime_generation
            .and_then(|generation| generation.checked_add(1))
            .ok_or(SandboxStoreError::Conflict)?;
        let offered =
            super::support::runtime_capabilities(self.dependencies.adapter.capabilities());
        if offered.require(agent.capabilities.iter()).is_err() {
            return self
                .reserve_restart_rollback(
                    store,
                    agent,
                    &live_lease,
                    RollbackCause::EffectRefused,
                    &trace,
                    custody.initial_expiry_ms(),
                    custody.now_ms(),
                    false,
                    "capability_refused",
                )
                .await;
        }
        let stage_started = tokio::time::Instant::now();
        let attachment = self
            .dependencies
            .registry
            .attach(
                agent.id.clone(),
                source.conversation_id,
                generation,
                live_lease.op_fence,
                agent.capabilities.clone(),
                channel.input,
                receiver,
                self.dependencies.updates.clone(),
            )
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        trace.phase_ok("registry_stage", elapsed_ms(stage_started));

        let commit_started = tokio::time::Instant::now();
        let state = store
            .publish_scoped_restart_ready(
                agent,
                &live_lease,
                &dispatch,
                &acknowledgement,
                &layer2_core::now_rfc3339(),
            )
            .await;
        self.finish_restart_ready_publication(&attachment, state, commit_started, &custody, &trace)
            .await
    }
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
