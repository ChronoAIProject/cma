use crate::agent::Agent;
use crate::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::{ProviderRequest, Sandbox};
use crate::status::{AgentStatus, SandboxStatus};

use super::agent_restart::AgentRuntimeLineage;

/// Eligibility for a provider absence check. The retained receipt identifies the
/// last generation, but only the provider can confirm that it has disappeared.
// formal: open — Prove the scoped lease, stop intent, Agent incarnation and parent lineage.
pub fn missing_runtime_stop_is_eligible<Request: ProviderRequest>(
    agent: &Agent,
    sandbox: &Sandbox<Request>,
    claim_generation: impl FnOnce(&Request) -> u64,
) -> bool {
    let Some(generation) = missing_runtime_parent_generation(sandbox, claim_generation) else {
        return false;
    };
    agent.status == AgentStatus::Stopping
        && agent.operation_lease().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::StopAgent && lease.phase == OpExecPhase::Executing
        })
        && agent.requested_stop_reason.is_some()
        && agent.work.cleanup_debt.is_empty()
        && agent.conversation.conversation_id.is_some()
        && agent.conversation.runtime_generation == Some(generation)
        && agent.sandbox_id == sandbox.id
        && agent.owner == sandbox.owner
}

/// Eligibility for settling an admitted dispatched restart teardown after the
/// parent's native runtime binding was already stripped or torn down from Pause.
/// Still requires exact native retained-home lineage and fresh provider absence.
// formal: open — Prove the exact restart and retained native Home lineage before provider absence.
pub fn missing_runtime_restart_teardown_is_eligible<Request: ProviderRequest>(
    agent: &Agent,
    sandbox: &Sandbox<Request>,
    source_runtime: &AgentRuntimeLineage,
    claim_generation: impl FnOnce(&Request) -> u64,
) -> bool {
    let Some(generation) = missing_runtime_parent_generation(sandbox, claim_generation) else {
        return false;
    };
    let home_identity = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .and_then(|home| home.identity().ok());
    agent.status == AgentStatus::Restarting
        && agent.operation_lease().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::RestartAgent
                && lease.phase == OpExecPhase::FencingRollback
        })
        && agent.ready_at.is_some()
        && agent.requested_stop_reason.is_some()
        && agent.work.cleanup_debt.is_empty()
        && agent.conversation.conversation_id.is_some()
        && agent
            .conversation
            .runtime_generation
            .is_some_and(|agent_generation| agent_generation > 0)
        && agent.sandbox_id == sandbox.id
        && agent.owner == sandbox.owner
        && source_runtime.sandbox_id == sandbox.id
        && source_runtime.generation == generation
        && home_identity.as_ref() == Some(&source_runtime.home_identity)
        && !source_runtime.boot_id.trim().is_empty()
}

// formal: open — Prove retiring parent, absent assignment and exact native claim generation and custody.
fn missing_runtime_parent_generation<Request: ProviderRequest>(
    sandbox: &Sandbox<Request>,
    claim_generation: impl FnOnce(&Request) -> u64,
) -> Option<u64> {
    let lifecycle = &sandbox.lifecycle;
    let eligible = sandbox.status == SandboxStatus::Retiring
        && sandbox.in_flight_operation().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::RetireSandbox && lease.phase == OpExecPhase::Executing
        })
        && sandbox.runtime.is_none()
        && lifecycle.suspended_runtime.is_none()
        && lifecycle.runtime_provision.is_none()
        && lifecycle.failed_provision.is_none()
        && lifecycle.home_recovery.is_none()
        && lifecycle.home_restore.is_none()
        && lifecycle.superseded_homes.is_empty()
        && !sandbox.retirement_archive_pending()
        && sandbox.validate().is_ok();
    if !eligible {
        return None;
    }
    let home = lifecycle.home.as_ref()?;
    if home.released || !home.request.policy.is_native_vct() {
        return None;
    }
    let origin = home.receipt.as_ref()?.native_authority.as_ref()?;
    let generation = claim_generation(&origin.claim.request);
    (generation > 0
        && generation == lifecycle.runtime_generation_high_water
        && home.retained_native_claim() == Some(&origin.claim))
    .then_some(generation)
}
