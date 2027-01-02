//! CMA callbacks for the persisted Agent startup Open codecs.
use crate::sandbox::worker::fenced_timeout::{
    OperationContext, QuiescenceProof, RollbackConfirmation,
};
use cma_am_mongo_primitives::guarded::GuardedWriteError;
use cma_operation_runner::fenced_timeout::RollbackObservation;
use cma_core_store::startup_open;
pub(crate) use cma_core_store::startup_open::{
    record_skills, startup_command_operation, startup_open_provenance, StartupSkillFailure,
    StartupWorktreeRefusal, INVALID_SKILL_PIN, RECORD_SKILLS, RESOLVED_SKILLS, SKILL_FAILURE,
    WORKTREE_REFUSAL,
};
use cma_operation_runner::fenced_timeout::{
    start_agent_rules::startup_worktree_rollback_matches, RollbackObservation,
};
use layer2_core::sandbox::store::{AgentStartupClaim, AgentStartupReady, SandboxStoreError};
use layer2_core::sandbox::{Agent, ResolvedAgentSkill};
use layer3_adapter::wire::v4::{MutationProvenance, OpenAgentCompletePayload};
use mongodb::bson::Document;

pub(crate) enum StartupRollbackProof {
    Purged(QuiescenceProof),
    Worktree(StartupWorktreeRefusal),
}

impl RollbackConfirmation for StartupRollbackProof {
    // formal: no decision — Forward the original proof fields with their existing variant.
    fn observation(&self) -> RollbackObservation<'_> {
        match self {
            Self::Purged(proof) => RollbackObservation::Quiescence(proof.observation()),
            Self::Worktree(refusal) => RollbackObservation::StartupWorktree {
                effect_key: &refusal.effect_key,
                request_digest: refusal.request_sha256.as_bytes(),
                detail: &refusal.detail,
            },
        }
    }
}

pub(crate) fn matches_worktree_refusal(
    refusal: &StartupWorktreeRefusal,
    context: &OperationContext,
) -> bool {
    let expected = context
        .keys()
        .supervisor_operation_key("open_agent_complete");
    startup_worktree_rollback_matches(
        context.lease.op_kind,
        context.lease.phase,
        expected.as_str(),
        &refusal.effect_key,
        refusal.request_sha256.as_bytes(),
        &refusal.detail,
    )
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

pub(super) fn startup_attachment(
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    provenance: &MutationProvenance,
) -> Result<Document, GuardedWriteError> {
    startup_open::startup_attachment(claim, proof, provenance).map_err(GuardedWriteError::Invalid)
}
