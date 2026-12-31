use crate::sandbox::worker::fenced_timeout::{
    OperationContext, QuiescenceProof, RollbackConfirmation,
};
use cma_am_mongo_primitives::guarded::GuardedWriteError;
use cma_operation_runner::fenced_timeout::{
    startup_worktree_rollback_evidence, startup_worktree_rollback_scope,
};
use layer2_core::sandbox::store::{AgentStartupClaim, AgentStartupReady, SandboxStoreError};
use layer2_core::sandbox::{Agent, ResolvedAgentSkill, TypedFailure};
use layer3_adapter::wire::v4::OpenAgentCompletePayload;
use mongodb::bson::{doc, Bson, Document};

pub(crate) const RESOLVED_SKILLS: &str = "startup_open_resolved_skills";
pub(crate) const RECORD_SKILLS: &str = "record.work.resolved_skills";
pub(crate) const SKILL_FAILURE: &str = "startup_skill_failure";
pub(crate) const INVALID_SKILL_PIN: &str =
    "Agent Open skill pin does not match its profile and payload";

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StartupSkillFailure {
    Invalid,
    Missing,
    NotFound,
}

impl StartupSkillFailure {
    pub(crate) fn public_failure(self) -> TypedFailure {
        let (class, detail) = match self {
            Self::Invalid => (
                "agent_skill_invalid",
                "Resolved Agent skill material is invalid",
            ),
            Self::Missing => (
                "agent_skill_material_missing",
                "The retained Agent home has no pinned skill material",
            ),
            Self::NotFound => (
                "agent_skill_not_found",
                "An Agent profile skill is unavailable",
            ),
        };
        TypedFailure {
            class: class.into(),
            detail: detail.into(),
        }
    }
}

pub(crate) enum StartupRollbackProof {
    Purged(QuiescenceProof),
    Worktree(StartupWorktreeRefusal),
}

impl RollbackConfirmation for StartupRollbackProof {
    fn matches(&self, context: &OperationContext) -> bool {
        match self {
            Self::Purged(proof) => proof.matches(context),
            Self::Worktree(refusal) => refusal.matches(context),
        }
    }
}

pub(crate) const WORKTREE_REFUSAL: &str = "startup_worktree_refusal";

#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StartupWorktreeRefusal {
    pub(crate) effect_key: String,
    pub(crate) request_sha256: String,
    pub(crate) detail: String,
    pub(crate) observed_on_purge: bool,
}

impl StartupWorktreeRefusal {
    // formal: core — Check the StartAgent rollback scope before deriving its original Open key, then validate the stored evidence. | fenced_timeout::driver::startup_worktree_rollback_evidence
    pub(crate) fn matches(&self, context: &OperationContext) -> bool {
        if !startup_worktree_rollback_scope(context.lease.op_kind, context.lease.phase) {
            return false;
        }
        let open_key = context.keys().supervisor_operation_key("open_agent_complete");
        startup_worktree_rollback_evidence(
            open_key.as_str(),
            &self.effect_key,
            &self.request_sha256,
            &self.detail,
        )
    }

    pub(crate) fn failure(&self) -> TypedFailure {
        TypedFailure {
            class: "agent_runtime_rejected".into(),
            detail: format!("agent_worktree_checkout_retained: {}", self.detail),
        }
    }
}

/// The command keeps its original admission identity across a Worktree replacement.
pub(in crate::store) fn startup_command_operation(
    row: &Document,
    agent: &Agent,
    lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
) -> Result<Document, SandboxStoreError> {
    let keys = if agent.is_worktree_recovery_startup(lease) {
        let origin = row
            .get_document("startup_command_origin")
            .map_err(invalid_command_origin)?;
        let operation = origin.get_str("op_id").map_err(invalid_command_origin)?;
        let fence = origin
            .get_i64("originating_fence")
            .map_err(invalid_command_origin)?;
        let fence = u64::try_from(fence).map_err(invalid_command_origin)?;
        if operation.is_empty() || fence == 0 || fence >= lease.originating_fence() {
            return Err(invalid_command_origin("invalid recovered startup identity"));
        }
        let keys = layer2_core::DeterministicKeyTree::new(agent.id.as_str(), operation, fence);
        return Ok(doc! {
            "op_id": operation,
            "admission_key": keys.supervisor_operation_key("open_agent_complete").as_str(),
        });
    } else {
        lease.effect_keys(agent.id.as_str())
    };
    Ok(doc! {
        "op_id": &lease.op_id,
        "admission_key": keys.supervisor_operation_key("open_agent_complete").as_str(),
    })
}

fn invalid_command_origin(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Corrupt(format!("Invalid startup command origin: {error}"))
}

pub(crate) fn record_skills(row: &Document) -> Option<&Bson> {
    row.get_document("record")
        .ok()?
        .get_document("work")
        .ok()?
        .get("resolved_skills")
        .filter(|value| !matches!(value, Bson::Null))
}

pub(in crate::store) fn matches_new_skill_pin(
    row: &Document,
    current: &Agent,
    claim: &AgentStartupClaim,
) -> Result<bool, SandboxStoreError> {
    let (Some(skills), Some(pinned), Some(payload), Some(provenance)) = (
        current.work.resolved_skills.as_ref(),
        row.get(RESOLVED_SKILLS),
        row.get("startup_open_payload"),
        startup_open_provenance(claim),
    ) else {
        return Ok(false);
    };
    use super::super::sandbox_mongo::record_bson;
    let payload: OpenAgentCompletePayload =
        mongodb::bson::deserialize_from_bson(payload.clone())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let expected_key = claim
        .lease
        .effect_keys(claim.agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    Ok(row.get("startup_open_provenance")
        == Some(&record_bson(&provenance).map_err(SandboxStoreError::Corrupt)?)
        && pinned == &record_bson(skills).map_err(SandboxStoreError::Corrupt)?
        && payload.rt_op_id == expected_key.as_str()
        && payload.resources.agent_id.as_str() == claim.agent.id.as_str()
        && payload.resources.worktree.workspace == claim.workspace.name
        && payload.resources.worktree.name == claim.worktree.name
        && claim.workspace.resolved_commit.as_ref() == Some(&payload.resources.base)
        && resolved_skills(row, current, &payload, None).is_ok())
}

pub(crate) fn resolved_skills(
    row: &Document,
    agent: &Agent,
    payload: &OpenAgentCompletePayload,
    supplied: Option<&[ResolvedAgentSkill]>,
) -> Result<Vec<ResolvedAgentSkill>, SandboxStoreError> {
    let corrupt = || SandboxStoreError::InvalidTransaction(INVALID_SKILL_PIN);
    let pinned = row
        .get(RESOLVED_SKILLS)
        .cloned()
        .map(mongodb::bson::deserialize_from_bson::<Vec<ResolvedAgentSkill>>)
        .transpose()
        .map_err(|_| corrupt())?;
    let references = &agent.profile.content.skills;
    let runtime_skills = &payload.resources.skills;
    let material = match pinned
        .as_deref()
        .or(supplied)
        .or(agent.work.resolved_skills.as_deref())
    {
        Some(material) => material.to_vec(),
        // Earlier Open pins retained archive identity but omitted the catalog
        // display name. Reuse the pinned archive on replay.
        None => references
            .iter()
            .zip(runtime_skills)
            .map(|(reference, skill)| {
                Ok(ResolvedAgentSkill {
                    source: reference.source,
                    id: reference.id.clone(),
                    name: None,
                    version: skill.version.clone().ok_or_else(corrupt)?,
                    archive_sha256: skill.archive_sha256.clone(),
                })
            })
            .collect::<Result<Vec<_>, SandboxStoreError>>()?,
    };
    if supplied.is_some_and(|supplied| supplied != material)
        || agent
            .work
            .resolved_skills
            .as_ref()
            .is_some_and(|existing| existing != &material)
        || crate::sandbox::validate_skill_selection(references, &material).is_err()
        || material.len() != runtime_skills.len()
        || material.iter().zip(runtime_skills).any(|(skill, runtime)| {
            skill.id.as_str() != runtime.id
                || Some(&skill.version) != runtime.version.as_ref()
                || skill.archive_sha256 != runtime.archive_sha256
        })
    {
        return Err(corrupt());
    }
    Ok(material)
}

pub(in crate::store) fn startup_open_provenance(
    claim: &AgentStartupClaim,
) -> Option<layer3_adapter::wire::v4::MutationProvenance> {
    use layer3_adapter::wire::v4::{MutationProvenance, RuntimeIdentity};
    let runtime = claim.sandbox.runtime.as_ref()?;
    let generation = runtime
        .provision_generation
        .filter(|generation| *generation > 0)?;
    let boot_id = runtime
        .boot_id
        .clone()
        .filter(|_| runtime.valid_boot_id())?;
    let home_identity = claim
        .sandbox
        .lifecycle
        .home
        .as_ref()?
        .attachment()?
        .identity()
        .ok()?;
    Some(MutationProvenance {
        originating_fence: claim.lease.originating_fence(),
        runtime: RuntimeIdentity {
            sandbox_id: claim.sandbox.id.to_string(),
            generation,
            home_identity,
            boot_id,
        },
        workspace_id: Some(claim.workspace.id.to_string()),
    })
}

pub(super) fn startup_attachment(
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    provenance: &layer3_adapter::wire::v4::MutationProvenance,
) -> Result<Document, GuardedWriteError> {
    let runtime = claim
        .sandbox
        .runtime
        .as_ref()
        .ok_or_else(|| invalid_startup("missing Agent startup runtime"))?;
    Ok(doc! {
        "version": 1_i64,
        "runtime_id": &runtime.runtime_id,
        "provision_generation": i64::try_from(provenance.runtime.generation).map_err(invalid_startup)?,
        "boot_id": &provenance.runtime.boot_id,
        "rt_op_id": &proof.effect_key,
        "authority_fence": i64::try_from(proof.authority_fence).map_err(invalid_startup)?,
        "conversation_id": &proof.conversation_id,
        "conversation_generation": i64::try_from(proof.runtime_generation).map_err(invalid_startup)?,
        "stream_id": Bson::Null,
    })
}

fn invalid_startup(error: impl std::fmt::Display) -> GuardedWriteError {
    GuardedWriteError::Invalid(error.to_string())
}
