use layer2_core::sandbox::store::AgentStartupClaim;
use layer3_adapter::wire::v4::{OpenAgentCompleteRequest, OpenAgentCompleteResponse};
use layer3_adapter::{AdapterError, RuntimeOptions};

use super::super::{AgentOpenError, AgentOperationClaim};
use crate::sandbox::agent_worker::{inspection_park, startup_timing::StartupTiming, AgentWorker};
use crate::sandbox::runtime_attachment::{
    direct_open_runtime, needs_fresh_open_inspection, open_agent_once,
};

impl AgentOperationClaim {
    /// Attempts direct `StartAgent` Open using an already-hydrated handle
    /// without running a throwaway unowned hydration probe. Cold replicas miss
    /// in memory (`unknown runtime`) and fall back to `inspect_claimed_runtime`
    /// under the active owner scope so ownership negotiates on the serving pool.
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
        let takeover = self.context.lease.op_fence > self.context.lease.originating_fence();
        let adapter = worker.dependencies.adapter.as_ref();
        timing.completed("open_context");
        let started = tokio::time::Instant::now();
        let open = open_agent_once(adapter, &runtime, request, options);
        let reply = if takeover {
            inspection_park::observe(
                &startup.agent,
                &startup.sandbox,
                Some(&self.context.lease),
                None,
                open,
            )
            .await
        } else {
            open.await
        };
        if needs_fresh_open_inspection(&reply) {
            return Ok(None);
        }
        worker.observe_runtime_startup(&startup.sandbox, started, &reply);
        if takeover && reply.is_ok() {
            if !scope_is_current() {
                return Err(AgentOpenError::Superseded);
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
