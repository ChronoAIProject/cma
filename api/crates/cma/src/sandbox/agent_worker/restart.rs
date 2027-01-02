//! Reopen a retained conversation under its admitted runtime and current work lease.
use super::{
    restart_teardown::runtime_identity,
    support::{runtime_options, AgentContext},
    AgentWorker,
};
use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
use crate::sandbox::worker::fenced_timeout::RESTART_AGENT_ROLLBACK_HEADROOM_MS;
pub(super) use cma_operation_runner::fenced_timeout::restart_agent_rules::CustodyLoss;
use cma_operation_runner::fenced_timeout::{
    restart_agent::{finish_restart, RestartCompletion},
    restart_agent_rules::{
        restart_attachment_step, restart_generation, restart_observation, restart_recovery,
        restart_timer, RestartAction, RestartAttachmentStep, RestartObservation, RestartPending,
        RestartReady, RestartRecovery, RestartTimer,
    },
};
use layer2_core::agent_ownership::{LifecycleLeaseClaim, LifecycleResource, TrackedLifecycleLease};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{
    store::{AgentRestartSource, AgentRuntimeLineage, SandboxStoreError},
    Agent,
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
use std::sync::Arc;
use std::time::{Duration, SystemTime};

impl AgentWorker {
    // formal: no decision — Select ownership tracking and carry the returned watch or refusal. Uses cma_operation_runner::fenced_timeout::control_helper_rules::control_tracking.
    pub(super) fn track_control_lease(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
    ) -> Result<Option<Arc<TrackedLifecycleLease>>, ()> {
        use cma_operation_runner::fenced_timeout::control_helper_rules::{
            control_tracking, ControlTracking,
        };
        let coordinator = self.config.ownership.as_ref();
        let mut observed = None;
        loop {
            match control_tracking(coordinator, observed.take()) {
                ControlTracking::Untracked => return Ok(None),
                ControlTracking::Track(coordinator) => {
                    observed = Some(coordinator.track_lifecycle_lease(LifecycleLeaseClaim {
                        resource: LifecycleResource::Agent,
                        resource_id: agent.id.as_str().to_owned(),
                        status: agent.status.as_str().to_owned(),
                        lease: lease.clone(),
                    }));
                }
                ControlTracking::Tracked(watch) => return Ok(Some(watch)),
                ControlTracking::Refused => return Err(()),
            }
        }
    }

    // formal: blocked — Send the Restart and reconnect the selected conversation. | async runtime and attachment calls | The typed receipt and reconnect rules select the original acknowledgement and exact returned conversation. | sandbox::agent_worker_tests::cleanup_scheduling_tests::durable_control_tests::boundaries::c5_stop_first_prompt_restart_without_conflict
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
        use cma_operation_runner::fenced_timeout::restart_receiver_rules::{
            restart_observed_value, restart_reconnected,
        };
        let observed = match &evidence {
            DurableAgentControlReceipt::Restart {
                provenance,
                response,
            } => Ok((provenance, response)),
            other => Err(other),
        };
        let Some((provenance, response)) = restart_observed_value(observed) else {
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
        if !restart_reconnected(conversation, channel.conversation_id.as_deref()) {
            return Err(AdapterError::Rejected(
                "attached Restart conversation changed".into(),
            ));
        }
        Ok((evidence, channel))
    }

    // formal: blocked — Read the selected runtime's ready process status. | async cached or provider runtime observation | The restart_runtime_read and restart_pin_runtime rules select the read and exact persisted runtime identity. | sandbox::agent_worker_tests::cleanup_scheduling_tests::durable_control_tests::observations::scoped_restart_publishes_one_sandbox_ready_event
    async fn runtime_is_pinned(&self, context: &AgentContext, pin: &AgentRuntimeLineage) -> bool {
        use cma_operation_runner::fenced_timeout::restart_receiver_rules::{
            restart_observed_value, restart_runtime_read, RuntimeRead,
        };
        use cma_operation_runner::fenced_timeout::restart_store_rules::{
            restart_pin_runtime, RestartPinRuntime,
        };
        let status = match restart_runtime_read(
            context.sandbox.status,
            context.sandbox.in_flight_operation(),
            context.workspace.status,
            context.worktree.status,
            context.runtime_status.as_ref(),
        ) {
            RuntimeRead::Refuse => return false,
            RuntimeRead::Inspect(status) => status.ready_process_identity().map_err(Into::into),
            RuntimeRead::Fetch => self
                .dependencies
                .adapter
                .runtime_status(&context.runtime)
                .await
                .and_then(|status| status.ready_process_identity().map_err(Into::into)),
        };
        let Some(identity) = restart_observed_value(status) else {
            return false;
        };
        restart_pin_runtime(
            RestartPinRuntime {
                sandbox: &identity.sandbox_id,
                generation: identity.generation,
                home: &identity.home_identity,
                boot: &identity.boot_id,
            },
            RestartPinRuntime {
                sandbox: pin.sandbox_id.as_str(),
                generation: pin.generation,
                home: &pin.home_identity,
                boot: &pin.boot_id,
            },
        )
    }
}

// formal: no decision — Build the receiver request only for the exact executing Restart and original fence. Uses cma_operation_runner::fenced_timeout::control_helper_rules::restart_request_lease.
fn restart_request(
    agent: &Agent,
    source: &AgentRestartSource,
    lease: &ActiveOpLease,
    attachment: &AgentOpenRequest,
) -> Result<RestartAgentRequest, AdapterError> {
    let originating_fence = lease.originating_fence();
    if !cma_operation_runner::fenced_timeout::control_helper_rules::restart_request_lease(
        lease.op_kind,
        lease.phase,
        lease.op_fence,
        originating_fence,
    ) {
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

fn current_time_ms() -> Result<i64, SandboxStoreError> {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .ok_or(SandboxStoreError::Conflict)
}

// Use the latest confirmed expiry for each transaction's local time budget.
// The store still checks the exact fence, phase and absolute deadline.
// formal: no decision — Select the original or compatible observed lease from the custody watch. Uses cma_operation_runner::fenced_timeout::control_helper_rules::confirmed_control_lease.
pub(super) fn confirmed_control_lease(
    tracked: Option<&TrackedLifecycleLease>,
    original: &ActiveOpLease,
) -> Result<ActiveOpLease, SandboxStoreError> {
    let subscription = tracked.map(TrackedLifecycleLease::subscribe);
    let watched = subscription.as_ref().map(|watch| watch.borrow());
    cma_operation_runner::fenced_timeout::control_helper_rules::confirmed_control_lease(
        original,
        watched
            .as_ref()
            .map(|watch| watch.as_ref().map(|claim| &claim.lease)),
    )
    .cloned()
    .ok_or(SandboxStoreError::Conflict)
}

fn restart_execution_cutoff_ms(lease: &ActiveOpLease) -> i64 {
    lease
        .deadline_at_ms
        .saturating_sub(RESTART_AGENT_ROLLBACK_HEADROOM_MS)
}

#[cfg(test)]
fn restart_deadline_remaining(lease: &ActiveOpLease, now_ms: i64) -> Duration {
    let remaining = restart_execution_cutoff_ms(lease).saturating_sub(now_ms);
    Duration::from_millis(u64::try_from(remaining).unwrap_or_default())
}

// formal: blocked — Wait for the current control lease to expire or be withdrawn. | Tokio time and watch | Sample the observed expiry, respond to each renewal and end immediately for a withdrawn watch. | sandbox::agent_worker::restart::tests::restart_custody_wait_expires_when_untracked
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

// formal: blocked — Prefer a ready timer, then custody loss, then the provider reply. | async | Observe Tokio's biased polls with simultaneous readiness. | sandbox::agent_worker::restart::tests::restart_race_prefers_timer_then_custody
async fn restart_effect_race<R, E>(
    timeout: impl std::future::Future<Output = ()>,
    timer: RestartObservation<R, E>,
    custody: impl std::future::Future<Output = CustodyLoss>,
    effect: impl std::future::Future<Output = RestartObservation<R, E>>,
) -> RestartObservation<R, E> {
    tokio::select! {
        biased;
        () = timeout => timer,
        loss = custody => RestartObservation::Custody(loss),
        observed = effect => observed,
    }
}

impl AgentWorker {
    // formal: blocked — Drive the claimed Restart from retained source and confirmed pin to publication. | async Store, runtime and attachment calls | Preserve pin confirmation, timer priority, fresh custody, release before the post-supersession clock and rollback at equality. | sandbox::agent_worker_tests::cleanup_scheduling_tests::durable_control_tests::boundaries::c5_restart_45s_late_open_cannot_publish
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
        let (deadline_timeout, timer) = match restart_timer(
            lease.deadline_at_ms,
            now_ms,
            self.config.open_timeout.as_nanos(),
        ) {
            RestartTimer::Rollback => {
                return rollback_inline(RollbackCause::Deadline, tracked_lease).await;
            }
            RestartTimer::Cutoff { remaining_ms } => (
                Duration::from_millis(remaining_ms),
                RestartObservation::CutoffTimer,
            ),
            RestartTimer::OpenTimeout => (self.config.open_timeout, RestartObservation::OpenTimer),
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
        let observed = restart_effect_race(
            tokio::time::sleep(deadline_timeout),
            timer,
            wait_for_control_custody_loss(tracked_lease.as_deref(), lease, &wall_clock),
            async {
                match effect.await {
                    Ok(result) => RestartObservation::Attached(result),
                    Err(AdapterError::StaleFence { .. }) => RestartObservation::StaleFence,
                    Err(AdapterError::AccessRevoked) => RestartObservation::AccessRevoked,
                    Err(error) => RestartObservation::Failed(error),
                }
            },
        )
        .await;
        let (acknowledgement, channel) = match restart_observation(observed) {
            RestartAction::Continue(result) => result,
            RestartAction::StaleFence => return Ok(Outcome::StaleFence),
            RestartAction::Superseded => return Ok(Outcome::Superseded),
            RestartAction::Rollback => {
                tracing::warn!(
                    agent_id = %agent.id,
                    operation_id = %lease.op_id,
                    op_fence = lease.op_fence,
                    reached_deadline = true,
                    "RestartAgent attempt timed out"
                );
                return rollback_inline(RollbackCause::Deadline, tracked_lease).await;
            }
            RestartAction::SampleClock(pending) => {
                let recovery = restart_recovery(&pending, cutoff_ms, current_time_ms())?;
                let reached_deadline = recovery == RestartRecovery::Rollback;
                match pending {
                    RestartPending::OpenTimer => tracing::warn!(
                        agent_id = %agent.id,
                        operation_id = %lease.op_id,
                        op_fence = lease.op_fence,
                        reached_deadline,
                        "RestartAgent attempt timed out"
                    ),
                    RestartPending::Custody(_) if reached_deadline => tracing::warn!(
                        agent_id = %agent.id,
                        operation_id = %lease.op_id,
                        op_fence = lease.op_fence,
                        "RestartAgent custody ended at deadline; rolling back inline"
                    ),
                    RestartPending::Custody(custody) => tracing::warn!(
                        agent_id = %agent.id,
                        operation_id = %lease.op_id,
                        op_fence = lease.op_fence,
                        withdrawn = custody == CustodyLoss::Withdrawn,
                        "RestartAgent worker lease lost before deadline"
                    ),
                    RestartPending::Failed(error) => tracing::warn!(
                        agent_id = %agent.id,
                        operation_id = %lease.op_id,
                        op_fence = lease.op_fence,
                        reached_deadline,
                        error = %error,
                        "RestartAgent effect failed"
                    ),
                }
                return match recovery {
                    RestartRecovery::Rollback => {
                        rollback_inline(RollbackCause::Deadline, tracked_lease).await
                    }
                    RestartRecovery::StaleFence => Ok(Outcome::StaleFence),
                    RestartRecovery::Retry => Ok(Outcome::RetryScheduled),
                };
            }
        };
        let generation = restart_generation(agent.conversation.runtime_generation);
        let mut capability = None;
        let mut custody = None;
        let (generation, ready_lease) = loop {
            match restart_attachment_step(generation, capability, custody.take()) {
                RestartAttachmentStep::GenerationConflict => {
                    return Err(SandboxStoreError::Conflict)
                }
                RestartAttachmentStep::CheckCapability => {
                    let offered = super::support::runtime_capabilities(
                        self.dependencies.adapter.capabilities(),
                    );
                    capability = Some(offered.require(agent.capabilities.iter()).is_ok());
                }
                RestartAttachmentStep::ReserveRollback => {
                    return rollback_inline(RollbackCause::EffectRefused, tracked_lease).await;
                }
                RestartAttachmentStep::ReadCustody => {
                    custody = Some(confirmed_control_lease(tracked_lease.as_deref(), lease));
                }
                RestartAttachmentStep::RefuseCustody(error) => return Err(error),
                RestartAttachmentStep::Stage { generation, lease } => break (generation, lease),
            }
        };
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
        let write = match state {
            Ok(TransitionOutcome::Applied) => RestartReady::Applied,
            Ok(TransitionOutcome::StaleFence) => RestartReady::StaleFence,
            Ok(TransitionOutcome::Superseded) => RestartReady::Superseded,
            Err(error) => RestartReady::Failed(error),
        };
        let registry = &self.dependencies.registry;
        let completion = finish_restart(
            write,
            cutoff_ms,
            || registry.rollback(&attachment),
            current_time_ms,
            || registry.publish_and_activate(&attachment),
            || registry.recover_lost_publication(&attachment),
            || store.record_restart_choices(agent, &dispatch, lease.op_fence, restored_choices),
        )
        .await?;
        match completion {
            RestartCompletion::Published => Ok(Outcome::Published),
            RestartCompletion::Superseded => Ok(Outcome::Superseded),
            RestartCompletion::StaleFence => Ok(Outcome::StaleFence),
            RestartCompletion::RollbackAtCutoff => {
                rollback_inline(RollbackCause::Deadline, tracked_lease).await
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn restart_race_prefers_timer_then_custody() {
        use std::future::{pending, ready};

        let timer = RestartObservation::CutoffTimer;
        let custody = CustodyLoss::Withdrawn;
        let reply = RestartObservation::<u8, u8>::Attached(7);
        assert_eq!(
            restart_effect_race(ready(()), timer, ready(custody), ready(reply)).await,
            RestartObservation::CutoffTimer,
        );
        assert_eq!(
            restart_effect_race(
                pending(),
                RestartObservation::OpenTimer,
                ready(custody),
                ready(RestartObservation::<u8, u8>::Attached(7)),
            )
            .await,
            RestartObservation::Custody(custody),
        );
        assert_eq!(
            restart_effect_race(
                pending(),
                RestartObservation::OpenTimer,
                pending(),
                ready(RestartObservation::<u8, u8>::Attached(7)),
            )
            .await,
            RestartObservation::Attached(7),
        );
    }

    use super::*;

    #[test]
    fn restart_request_refuses_invalid_custody_before_rendering() {
        use layer2_core::sandbox::store::AgentStopReceipt;
        let sandbox = crate::store::agent_access_fixtures::sandbox("request");
        let workspace = crate::store::agent_access_fixtures::workspace(&sandbox, "request");
        let created = crate::store::agent_access_fixtures::admission(&workspace, "request")
            .materialize(&workspace)
            .unwrap();
        let agent = &created.agent;
        let source = AgentRestartSource {
            conversation_id: "retained-conversation".into(),
            stop: AgentStopReceipt {
                agent_id: agent.id.clone(),
                workspace_id: workspace.id.clone(),
                runtime: AgentRuntimeLineage {
                    sandbox_id: sandbox.id.clone(),
                    generation: 1,
                    boot_id: "retained-boot".into(),
                    home_identity: "retained-home".into(),
                },
                operation_id: "stop".into(),
                originating_fence: 1,
                completed_at: "2026-09-05T00:00:00Z".into(),
            },
            qualified_runtime: None,
            worktree_revision: created.worktree.revision,
            workspace_revision: workspace.revision,
            sandbox_revision: sandbox.revision,
        };
        let mut options = runtime_options(agent, &sandbox, &created.worktree);
        options.home_directory = "wrong-home".into();
        let open = AgentOpenRequest::new("restart", options, Some(source.conversation_id.clone()));
        for (kind, phase, fence) in [
            (MajorOpKind::StopAgent, OpExecPhase::Executing, 1),
            (MajorOpKind::RestartAgent, OpExecPhase::FencingRollback, 1),
            (MajorOpKind::RestartAgent, OpExecPhase::Executing, 0),
        ] {
            let mut lease =
                ActiveOpLease::successor(None, "restart".into(), kind, "worker".into(), 0).unwrap();
            lease.phase = phase;
            lease.op_fence = fence;
            assert!(matches!(
                restart_request(agent, &source, &lease, &open),
                Err(AdapterError::Rejected(detail)) if detail == "invalid admitted Agent Restart fence"
            ));
        }
        let lease = ActiveOpLease::successor(
            None,
            "restart".into(),
            MajorOpKind::RestartAgent,
            "worker".into(),
            0,
        )
        .unwrap();
        assert!(matches!(
            restart_request(agent, &source, &lease, &open),
            Err(AdapterError::Rejected(detail)) if detail == "Codex agent requires its own home and a worktree cwd"
        ));
    }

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
        assert_eq!(
            restart_deadline_remaining(&lease, cutoff - 250),
            Duration::from_millis(250)
        );
        assert!(restart_deadline_remaining(&lease, cutoff).is_zero());
    }

    #[tokio::test]
    async fn untracked_control_keeps_the_exact_original_lease() {
        let (worker, agent) =
            crate::sandbox::agent_worker_tests::context_overlap_fixture::unbound_worker().await;
        let lease = ActiveOpLease::successor(
            None,
            "stop".into(),
            MajorOpKind::StopAgent,
            "worker".into(),
            0,
        )
        .unwrap();
        let tracked = worker.track_control_lease(&agent, &lease).unwrap();
        assert!(tracked.is_none());
        assert_eq!(
            confirmed_control_lease(tracked.as_deref(), &lease).unwrap(),
            lease
        );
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
