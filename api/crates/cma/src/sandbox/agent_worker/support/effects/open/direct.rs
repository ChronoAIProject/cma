use cma_operation_runner::fenced_timeout::startup_open::{
    startup_open_after_hydration, StartupOpenFailure, StartupOpenHydration,
};
use cma_operation_runner::receiver::{startup_direct_confirmation, startup_lease_is_successor};
use cma_sandbox_ops::agent_worker::direct_open_rules::direct_open_hydration;
use layer2_core::sandbox::store::AgentStartupClaim;
use layer3_adapter::wire::v4::{OpenAgentCompleteRequest, OpenAgentCompleteResponse};
use layer3_adapter::{AdapterError, RuntimeOptions};

use super::super::{AgentOpenError, AgentOperationClaim};
use crate::sandbox::agent_worker::{inspection_park, startup_timing::StartupTiming, AgentWorker};
use crate::sandbox::runtime_attachment::{
    direct_open_runtime, hydrate_bound_runtime, needs_fresh_open_inspection, open_agent_once,
};

impl AgentOperationClaim {
    /// Attempts direct `StartAgent` Open using an already-hydrated handle. Cold
    /// replicas that miss in memory (`unknown runtime`) hydrate via K8s graph
    /// and Mongo authority proof without `pods.exec` (Layer 4 verifies exact
    /// runtime provenance on the fenced v4 `open_agent_complete` RPC) and retry
    /// once before falling back to `inspect_claimed_runtime`.
    // formal: blocked — Use startup_lease_is_successor before Open, direct_open_hydration before hydration, fenced_timeout::startup_open::startup_open_after_hydration before a resend, and startup_direct_confirmation on the actual reply before the scope check and handoff write.
    pub(super) async fn try_direct_open(
        &self,
        worker: &AgentWorker,
        (startup, boot_id): (&AgentStartupClaim, &str),
        (request, options): (&OpenAgentCompleteRequest, RuntimeOptions),
        timing: &mut StartupTiming,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<layer3_adapter::Result<OpenAgentCompleteResponse>>, AgentOpenError> {
        let Some(runtime) = direct_open_runtime(
            worker.dependencies.adapter.as_ref(),
            &worker.config.deployment_id,
            worker.dependencies.store.as_ref(),
            &startup.sandbox,
            (
                self.context.runtime_generation,
                boot_id,
                self.home_identity.as_str(),
            ),
            false,
        )
        .await
        else {
            return Ok(None);
        };
        let lease = self.context.lease.observe();
        let takeover = startup_lease_is_successor(&lease);
        let adapter = worker.dependencies.adapter.as_ref();
        let started = tokio::time::Instant::now();
        let attempt = async {
            let reply = open_agent_once(adapter, &runtime, request, options.clone()).await;
            let unavailable_message = match &reply {
                Err(AdapterError::Unavailable(message)) => Some(message.as_bytes()),
                _ => None,
            };
            if !direct_open_hydration(unavailable_message) {
                return reply;
            }
            let Some(binding) = startup.sandbox.runtime.as_ref() else {
                return reply;
            };
            let hydrated = hydrate_bound_runtime(
                adapter,
                &worker.config.deployment_id,
                worker.dependencies.store.as_ref(),
                &startup.sandbox,
                binding,
                false,
            )
            .await;
            match startup_open_after_hydration(reply, hydrated) {
                StartupOpenHydration::Retry(_first_reply) => {
                    open_agent_once(adapter, &runtime, request, options).await
                }
                StartupOpenHydration::Return(original) => original,
            }
        };
        let reply = if takeover {
            inspection_park::observe(
                &startup.agent,
                &startup.sandbox,
                Some(&self.context.lease),
                None,
                attempt,
            )
            .await
        } else {
            attempt.await
        };
        if needs_fresh_open_inspection(&reply) {
            return Ok(None);
        }
        timing.completed("open_context");
        worker.observe_runtime_startup(&startup.sandbox, started, &reply);
        if startup_direct_confirmation(&lease, &reply) {
            if !scope_is_current() {
                return Err(AgentOpenError(StartupOpenFailure::Superseded));
            }
            worker
                .confirm_inspection(&startup.agent, &startup.sandbox, &self.context.lease)
                .await
                .map_err(|_| {
                    AdapterError::Unavailable("Agent inspection handoff is unconfirmed".into())
                })?;
        }
        Ok(Some(reply))
    }
}
