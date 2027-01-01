//! Qualify the retained runtime used by a numbered Restart.
use std::future::Future;

use cma_operation_runner::fenced_timeout::restart_agent_rules::{
    restart_runtime_matches, RestartRuntime,
};
use layer2_core::sandbox::store::AgentRuntimeLineage;
use layer3_adapter::{AdapterError, RuntimeStatus};

use super::{restart_rules::restart_parents_ready, support::AgentContext};

// formal: blocked — Check the original parents, use the cached observation when present, and qualify the exact ready runtime. | Sandbox aggregate observation and Adapter status future | restart_parents_ready, restart_runtime_matches | restart_attempt::restart_runtime_uses_only_a_qualified_original_receiver
pub async fn runtime_is_pinned(
    context: &AgentContext,
    pin: &AgentRuntimeLineage,
    read: impl Future<Output = Result<RuntimeStatus, AdapterError>>,
) -> bool {
    if !restart_parents_ready(
        context.sandbox.status,
        context.sandbox.in_flight_operation().is_some(),
        context.workspace.status,
        context.worktree.status,
    ) {
        return false;
    }
    let status = match context.runtime_status.as_ref() {
        Some(status) => status.ready_process_identity().ok(),
        None => read
            .await
            .ok()
            .and_then(|status| status.ready_process_identity().ok()),
    };
    restart_runtime_matches(
        RestartRuntime {
            sandbox: pin.sandbox_id.as_str(),
            generation: pin.generation,
            home: &pin.home_identity,
            boot: &pin.boot_id,
        },
        status.as_ref().map(|identity| RestartRuntime {
            sandbox: &identity.sandbox_id,
            generation: identity.generation,
            home: &identity.home_identity,
            boot: &identity.boot_id,
        }),
    )
}
