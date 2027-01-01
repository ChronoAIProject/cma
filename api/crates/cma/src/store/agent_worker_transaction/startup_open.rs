//! CMA callbacks for the persisted Agent startup Open codecs.
use crate::sandbox::worker::fenced_timeout::OperationContext;
use cma_core_store::startup_open;
#[cfg(test)]
pub(crate) use cma_core_store::startup_open::startup_open_provenance;
pub(crate) use cma_core_store::startup_open::{
    record_skills, startup_command_operation, StartupSkillFailure, StartupWorktreeRefusal,
    INVALID_SKILL_PIN, RECORD_SKILLS, RESOLVED_SKILLS, SKILL_FAILURE, WORKTREE_REFUSAL,
};
use layer2_core::sandbox::store::{AgentStartupClaim, SandboxStoreError};
use layer2_core::sandbox::{Agent, ResolvedAgentSkill};
use layer3_adapter::wire::v4::OpenAgentCompletePayload;
use mongodb::bson::Document;

pub(crate) use cma_core_store::agent_log_segments::startup_failure::worktree_refusal::StartupRollbackProof;

pub(crate) fn matches_worktree_refusal(
    refusal: &StartupWorktreeRefusal,
    context: &OperationContext,
) -> bool {
    refusal.matches_open(&context.lease, context.resource_id())
}

pub(in crate::store) fn matches_new_skill_pin(
    row: &Document,
    current: &Agent,
    claim: &AgentStartupClaim,
) -> Result<bool, SandboxStoreError> {
    startup_open::matches_new_skill_pin(
        row,
        current,
        claim,
        crate::sandbox::validate_skill_selection,
    )
}

pub(crate) fn resolved_skills(
    row: &Document,
    agent: &Agent,
    payload: &OpenAgentCompletePayload,
    supplied: Option<&[ResolvedAgentSkill]>,
) -> Result<Vec<ResolvedAgentSkill>, SandboxStoreError> {
    startup_open::resolved_skills(
        row,
        agent,
        payload,
        supplied,
        crate::sandbox::validate_skill_selection,
    )
}
