//! Reconcile the exact Open on the runtime named by the admitted restart.
use layer2_core::sandbox::{
    store::{AgentRuntimeLineage, SandboxStoreError},
    Agent,
};
use layer3_adapter::wire::v4::{MutationProvenance, RuntimeIdentity, StopAgentPayload};
use layer3_adapter::wire::FencedRequest;
use layer3_adapter::{AdapterError, AgentSlot};

use super::restart_custody::{
    bounded_retry_delay, classify_store_error, CustodyStop, RestartCustody,
    DEFAULT_TRANSIENT_RETRY_MS,
};
use super::restart_spans::{elapsed_ms, RestartTerminal, RestartTrace};
use super::AgentWorker;
use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
use crate::sandbox::worker::fenced_timeout::Outcome;
use cma_am_mongo_primitives::guarded::TransitionOutcome;

pub(super) fn runtime_identity(value: &AgentRuntimeLineage) -> RuntimeIdentity {
    RuntimeIdentity {
        sandbox_id: value.sandbox_id.to_string(),
        generation: value.generation,
        home_identity: value.home_identity.clone(),
        boot_id: value.boot_id.clone(),
    }
}

impl AgentWorker {
    pub(super) async fn run_scoped_restart_rollback(
        &self,
        store: &crate::store::MongoSandboxStore,
        agent: &Agent,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        owner_epoch: Option<u64>,
    ) -> Result<Outcome, SandboxStoreError> {
        let mut trace = RestartTrace::new(agent, lease, owner_epoch, "restart_rollback_stop");
        trace.phase_ok("rollback_start", 0);

        let Some((incumbent, server_now_ms)) =
            store.scoped_restart_custody_snapshot(agent, lease).await?
        else {
            trace.terminal(RestartTerminal {
                outcome: "cancelled",
                reason: "custody_lost",
                old_expiry_ms: lease.lease_until_ms,
                new_expiry_ms: lease.lease_until_ms,
                remaining_deadline_ms: 0,
                cancelled: true,
                next_wake_ms: None,
            });
            return Ok(Outcome::StaleFence);
        };
        let coordinator = self.config.ownership.as_ref().ok_or_else(|| {
            SandboxStoreError::Unavailable("Agent lifecycle ownership is unavailable".into())
        })?;
        let custody = match RestartCustody::register(
            coordinator,
            layer2_core::agent_ownership::execution_authority(),
            &agent.id,
            incumbent.clone(),
            server_now_ms,
            false,
        ) {
            Ok(custody) => custody,
            Err(reason) => {
                trace.terminal(RestartTerminal {
                    outcome: "cancelled",
                    reason,
                    old_expiry_ms: incumbent.lease_until_ms,
                    new_expiry_ms: incumbent.lease_until_ms,
                    remaining_deadline_ms: 0,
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

        let source = store
            .scoped_restart_source(agent, &custody.latest_lease())
            .await?;
        trace.set_runtime(source.runtime().generation, &source.runtime().boot_id);
        let context = self
            .context(agent)
            .await
            .map_err(|failure| SandboxStoreError::Unavailable(failure.to_string()))?;
        let pin = runtime_identity(source.runtime());
        if context.sandbox.runtime.as_ref().is_none_or(|binding| {
            binding.boot_id.as_deref() != Some(pin.boot_id.as_str())
                || binding.provision_generation != Some(pin.generation)
        }) || context.worktree.revision != source.worktree_revision
            || context
                .sandbox
                .lifecycle
                .home
                .as_ref()
                .and_then(|home| home.attachment())
                .and_then(|home| home.identity().ok())
                .as_ref()
                != Some(&pin.home_identity)
        {
            return Ok(Outcome::Superseded);
        }
        let live_lease = match custody.verify_live() {
            Ok(live) => live,
            Err(stop) => return Ok(rollback_stop_outcome(&trace, &custody, stop)),
        };
        match store
            .reserve_scoped_restart_rollback(agent, &live_lease, None)
            .await?
        {
            TransitionOutcome::Applied => {}
            TransitionOutcome::StaleFence => return Ok(Outcome::StaleFence),
            TransitionOutcome::Superseded => return Ok(Outcome::Superseded),
        }
        let authority_fence = live_lease
            .op_fence
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        let request = FencedRequest::new_v4(
            authority_fence,
            StopAgentPayload {
                rt_op_id: live_lease
                    .effect_keys(agent.id.as_str())
                    .supervisor_operation_key("restart_rollback_stop")
                    .to_string(),
                slot: AgentSlot::new(agent.id.as_str()),
            },
            MutationProvenance {
                originating_fence: live_lease.originating_fence(),
                runtime: pin,
                workspace_id: Some(agent.workspace_id.to_string()),
            },
        );
        let stop_started = tokio::time::Instant::now();
        let reply = match custody
            .run_guarded(
                self.config.open_timeout,
                &trace,
                self.dependencies
                    .adapter
                    .stop_agent(&context.runtime, &request),
            )
            .await
        {
            Ok(Ok(reply)) => {
                trace.phase_ok("rollback_stop_rpc", elapsed_ms(stop_started));
                reply
            }
            Ok(Err(AdapterError::StaleFence { .. })) => return Ok(Outcome::StaleFence),
            Ok(Err(AdapterError::AccessRevoked)) => return Ok(Outcome::Superseded),
            Ok(Err(error)) => {
                let failure = super::support::adapter_failure(error);
                let delay = bounded_retry_delay(DEFAULT_TRANSIENT_RETRY_MS, 5_000);
                trace.phase_result(
                    "rollback_stop_rpc",
                    elapsed_ms(stop_started),
                    "retry",
                    Some("rollback_stop_transient"),
                );
                tracing::debug!(
                    agent_id = %agent.id,
                    operation_id = %live_lease.op_id,
                    retryable = failure.is_retryable(),
                    "Restart rollback Stop remains pending"
                );
                trace.terminal(RestartTerminal {
                    outcome: "retry",
                    reason: "rollback_stop_transient",
                    old_expiry_ms: custody.initial_expiry_ms(),
                    new_expiry_ms: custody.latest_lease().lease_until_ms,
                    remaining_deadline_ms: 0,
                    cancelled: false,
                    next_wake_ms: Some(delay.as_millis().min(u128::from(u64::MAX)) as u64),
                });
                return Ok(Outcome::Retry {
                    reason: "rollback_stop_transient",
                    delay,
                });
            }
            Err(stop) => return Ok(rollback_stop_outcome(&trace, &custody, stop)),
        };
        let acknowledgement = DurableAgentControlReceipt::stop(&request, reply)
            .map_err(|_| SandboxStoreError::Unavailable("agent_runtime_rejected".into()))?;
        let settle_lease = match custody.verify_live() {
            Ok(live) => live,
            Err(stop) => return Ok(rollback_stop_outcome(&trace, &custody, stop)),
        };
        let settle_started = tokio::time::Instant::now();
        let result = store
            .finish_scoped_restart_rollback(
                agent,
                &settle_lease,
                &acknowledgement,
                &layer2_core::now_rfc3339(),
            )
            .await;
        match result {
            Ok(TransitionOutcome::Applied) => {
                trace.phase_ok("rollback_settle", elapsed_ms(settle_started));
                trace.terminal(RestartTerminal {
                    outcome: "rolled_back",
                    reason: "rolled_back",
                    old_expiry_ms: custody.initial_expiry_ms(),
                    new_expiry_ms: custody.latest_lease().lease_until_ms,
                    remaining_deadline_ms: 0,
                    cancelled: false,
                    next_wake_ms: None,
                });
                Ok(Outcome::RolledBack)
            }
            Ok(TransitionOutcome::StaleFence) => Ok(Outcome::StaleFence),
            Ok(TransitionOutcome::Superseded) => Ok(Outcome::Superseded),
            Err(error) => {
                let (outcome, reason) = classify_store_error(&error);
                trace.phase_result(
                    "rollback_settle",
                    elapsed_ms(settle_started),
                    outcome,
                    Some(reason),
                );
                trace.terminal(RestartTerminal {
                    outcome,
                    reason,
                    old_expiry_ms: custody.initial_expiry_ms(),
                    new_expiry_ms: custody.latest_lease().lease_until_ms,
                    remaining_deadline_ms: 0,
                    cancelled: false,
                    next_wake_ms: None,
                });
                Err(error)
            }
        }
    }
}

fn rollback_stop_outcome(
    trace: &RestartTrace,
    custody: &RestartCustody,
    stop: CustodyStop,
) -> Outcome {
    match stop {
        CustodyStop::CustodyLost {
            reason,
            old_expiry_ms,
            ..
        } => {
            trace.terminal(RestartTerminal {
                outcome: "cancelled",
                reason,
                old_expiry_ms: custody.initial_expiry_ms(),
                new_expiry_ms: old_expiry_ms,
                remaining_deadline_ms: 0,
                cancelled: true,
                next_wake_ms: None,
            });
            if reason == "authority_revoked" {
                Outcome::Superseded
            } else {
                Outcome::StaleFence
            }
        }
        CustodyStop::LeaseExpired { old_expiry_ms, .. }
        | CustodyStop::OpenTimeout { old_expiry_ms, .. }
        | CustodyStop::DeadlineExceeded { old_expiry_ms, .. } => {
            let reason = stop.reason();
            let delay = bounded_retry_delay(DEFAULT_TRANSIENT_RETRY_MS, 5_000);
            trace.terminal(RestartTerminal {
                outcome: "retry",
                reason,
                old_expiry_ms: custody.initial_expiry_ms(),
                new_expiry_ms: old_expiry_ms,
                remaining_deadline_ms: 0,
                cancelled: true,
                next_wake_ms: Some(delay.as_millis().min(u128::from(u64::MAX)) as u64),
            });
            Outcome::Retry { reason, delay }
        }
    }
}
