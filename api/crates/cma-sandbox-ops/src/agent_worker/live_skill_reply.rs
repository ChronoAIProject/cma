//! Qualify the actual runtime receipt and classify the original provider error.

use layer3_adapter::{
    wire::v4::{InstallSkillRequest, InstallSkillResponse},
    AdapterError, AgentSkillUpgradeRefusal,
};

use super::skill_publication_rules::{
    live_skill_reply_matches, live_skill_route, LiveSkillReply, LiveSkillRoute,
};

#[derive(Debug, PartialEq, Eq)]
pub enum LiveSkillOutcome {
    Installed,
    Conflict,
    Failed(String),
    RuntimeHold(AdapterError),
    Retry,
}

// formal: blocked — Inspect the real Adapter reply and preserve the exact refusal or runtime-hold payload. | Layer 3 AdapterError and Runtime Wire install receipt | live_skill_reply_matches, AgentSkillInstallReceipt::matches and live_skill_route | skill_publication::live_skill_routes_every_adapter_reply
pub fn observe_live_skill_reply(
    result: Result<InstallSkillResponse, AdapterError>,
    request: &InstallSkillRequest,
) -> LiveSkillOutcome {
    let reply = match &result {
        Ok(reply) => {
            let envelope_matches = live_skill_reply_matches(
                request.authority_fence,
                reply.authority_fence,
                &request.request.rt_op_id,
                &reply.receipt.rt_op_id,
            );
            let installed_matches =
                envelope_matches.then(|| reply.receipt.installed.matches(&request.request.install));
            LiveSkillReply::Receipt {
                envelope_matches,
                installed_matches,
            }
        }
        Err(AdapterError::AccessRevoked | AdapterError::StaleFence { .. }) => {
            LiveSkillReply::Conflict
        }
        Err(AdapterError::Unsupported(_)) => LiveSkillReply::Unsupported,
        Err(AdapterError::SkillUpgradeRefused(_)) => LiveSkillReply::UpgradeRefused,
        Err(AdapterError::Rejected(_)) => LiveSkillReply::Rejected,
        Err(AdapterError::OperationIdentityConflict(_)) => LiveSkillReply::IdentityConflict,
        Err(AdapterError::RuntimeLedgerHold(_) | AdapterError::RuntimeStartupHold(_)) => {
            LiveSkillReply::RuntimeHold
        }
        Err(
            AdapterError::PromptNotWritten(_)
            | AdapterError::InputAuthorityUnavailable(_)
            | AdapterError::Unavailable(_)
            | AdapterError::DesktopStarting
            | AdapterError::DesktopFailed
            | AdapterError::NativeClaimNotReady(_)
            | AdapterError::InitializeWorkspaceDiscarded(_)
            | AdapterError::AdmittedSandboxSpecDrift
            | AdapterError::NativePoolConfigurationDrift
            | AdapterError::NativePoolBindingUidMismatch
            | AdapterError::NativePoolTargetWatermarkDrift
            | AdapterError::NativePoolTargetSuperseded
            | AdapterError::NativePoolDrainUnrecordedClaim
            | AdapterError::NativePoolDrainAttachedMember
            | AdapterError::NativePoolDefinitionAbsent { .. }
            | AdapterError::AtCapacity(_)
            | AdapterError::TransactionCleanupCapacityExhausted
            | AdapterError::RuntimeCapacity(_)
            | AdapterError::RuntimeContractMismatch(_)
            | AdapterError::RuntimeTargetStartupExited(_),
        ) => LiveSkillReply::Other,
    };
    match live_skill_route(reply, request.request.install.upgrade.is_some()) {
        LiveSkillRoute::Installed => LiveSkillOutcome::Installed,
        LiveSkillRoute::Conflict => LiveSkillOutcome::Conflict,
        LiveSkillRoute::Failed(code) => LiveSkillOutcome::Failed(code.to_owned()),
        LiveSkillRoute::UpgradeRefused => {
            let Err(AdapterError::SkillUpgradeRefused(reason)) = result else {
                unreachable!("only the original Skill upgrade refusal reaches this route");
            };
            LiveSkillOutcome::Failed(upgrade_refusal(reason))
        }
        LiveSkillRoute::RuntimeHold => {
            LiveSkillOutcome::RuntimeHold(result.expect_err("runtime hold reply"))
        }
        LiveSkillRoute::Retry => LiveSkillOutcome::Retry,
    }
}

// formal: core — Format the exact Runtime Wire refusal code and description. | AgentSkillUpgradeRefusal::code
pub fn upgrade_refusal(reason: AgentSkillUpgradeRefusal) -> String {
    format!("{}: {reason}", reason.code())
}
