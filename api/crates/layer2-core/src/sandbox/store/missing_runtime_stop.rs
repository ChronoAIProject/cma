use crate::sandbox::{Agent, AgentStatus, AgentWorkStep, Sandbox, SandboxStatus, SandboxWorkStep};

/// Eligibility for a provider absence check. The retained receipt identifies the
/// last generation, but only the provider can confirm that it has disappeared.
pub fn missing_runtime_stop_is_eligible(agent: &Agent, sandbox: &Sandbox) -> bool {
    let lifecycle = &sandbox.lifecycle;
    matches!(
        agent.status,
        AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval
    ) && agent.requested_stop_reason.is_some()
        && agent.work.step == AgentWorkStep::CloseProcess
        && agent.work.cleanup_debt.is_empty()
        && agent.conversation.conversation_id.is_some()
        && agent.sandbox_id == sandbox.id
        && agent.owner == sandbox.owner
        && sandbox.status == SandboxStatus::Retiring
        && sandbox.work.step == SandboxWorkStep::StopAgents
        && sandbox.runtime.is_none()
        && lifecycle.suspended_runtime.is_none()
        && lifecycle.runtime_provision.is_none()
        && lifecycle.operation.is_none()
        && lifecycle.checkpoint_capture.is_none()
        && lifecycle.failed_provision.is_none()
        && lifecycle.home_recovery.is_none()
        && lifecycle.home_restore.is_none()
        && lifecycle.superseded_homes.is_empty()
        && !sandbox.retirement_archive_pending()
        && lifecycle.home.as_ref().is_some_and(|home| {
            !home.released
                && home.request.policy.is_native_vct()
                && home
                    .receipt
                    .as_ref()
                    .and_then(|receipt| receipt.native_authority.as_ref())
                    .is_some_and(|origin| {
                        let generation = origin.claim.request.runtime_generation;
                        generation > 0
                            && generation == lifecycle.runtime_generation_high_water
                            && agent.conversation.runtime_generation == Some(generation)
                            && home
                                .native_pool
                                .as_ref()
                                .is_some_and(|native| native.claim.as_ref() == Some(&origin.claim))
                    })
        })
        && sandbox.validate().is_ok()
}
