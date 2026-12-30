//! Persisted Agent startup Open observations and replay codecs.
use cma_kit_mongo::record_bson;
use layer2_core::profiles::SkillRef;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{AgentStartupClaim, AgentStartupReady, SandboxStoreError};
use layer2_core::sandbox::{Agent, ResolvedAgentSkill, TypedFailure};
use layer3_adapter::wire::v4::OpenAgentCompletePayload;
use mongodb::bson::{doc, Bson, Document};

pub const RESOLVED_SKILLS: &str = "startup_open_resolved_skills";
pub const RECORD_SKILLS: &str = "record.work.resolved_skills";
pub const SKILL_FAILURE: &str = "startup_skill_failure";
pub const INVALID_SKILL_PIN: &str = "Agent Open skill pin does not match its profile and payload";

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartupSkillFailure {
    Invalid,
    Missing,
    NotFound,
}

impl StartupSkillFailure {
    // formal: open — Preserve the exact failure class and message for each stored skill disposition.
    pub fn public_failure(self) -> TypedFailure {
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

pub const WORKTREE_REFUSAL: &str = "startup_worktree_refusal";

#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartupWorktreeRefusal {
    pub effect_key: String,
    pub request_sha256: String,
    pub detail: String,
    pub observed_on_purge: bool,
}

impl StartupWorktreeRefusal {
    // formal: open — Match the startup rollback phase, exact operation key and retained refusal shape.
    pub fn matches_open(&self, lease: &ActiveOpLease, resource_id: &str) -> bool {
        lease.op_kind == MajorOpKind::StartAgent
            && lease.phase == OpExecPhase::FencingRollback
            && self.effect_key
                == lease
                    .effect_keys(resource_id)
                    .supervisor_operation_key("open_agent_complete")
                    .as_str()
            && self.request_sha256.len() == 64
            && self
                .request_sha256
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
            && !self.detail.is_empty()
    }

    // formal: open — Render the retained checkout refusal as the original typed failure.
    pub fn failure(&self) -> TypedFailure {
        TypedFailure {
            class: "agent_runtime_rejected".into(),
            detail: format!("agent_worktree_checkout_retained: {}", self.detail),
        }
    }
}

/// The command keeps its original admission identity across a Worktree replacement.
// formal: open — Preserve original admission identity and exact recovered fence ordering.
pub fn startup_command_operation(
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

// formal: open — Keep original command-origin error mapping and text.
fn invalid_command_origin(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Corrupt(format!("Invalid startup command origin: {error}"))
}

// formal: open — Return only the persisted non-null skill pin.
pub fn record_skills(row: &Document) -> Option<&Bson> {
    row.get_document("record")
        .ok()?
        .get_document("work")
        .ok()?
        .get("resolved_skills")
        .filter(|value| !matches!(value, Bson::Null))
}

// formal: open — Require exact admission, runtime resources, provenance and pin before replay.
pub fn matches_new_skill_pin<E>(
    row: &Document,
    current: &Agent,
    claim: &AgentStartupClaim,
    validate_selection: impl FnOnce(&[SkillRef], &[ResolvedAgentSkill]) -> Result<(), E>,
) -> Result<bool, SandboxStoreError> {
    let (Some(skills), Some(pinned), Some(payload), Some(provenance)) = (
        current.work.resolved_skills.as_ref(),
        row.get(RESOLVED_SKILLS),
        row.get("startup_open_payload"),
        startup_open_provenance(claim),
    ) else {
        return Ok(false);
    };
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
        && resolved_skills(row, current, &payload, None, validate_selection).is_ok())
}

// formal: open — Keep pin precedence, authoritative selection and exact payload resource matches.
pub fn resolved_skills<E>(
    row: &Document,
    agent: &Agent,
    payload: &OpenAgentCompletePayload,
    supplied: Option<&[ResolvedAgentSkill]>,
    validate_selection: impl FnOnce(&[SkillRef], &[ResolvedAgentSkill]) -> Result<(), E>,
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
        || validate_selection(references, &material).is_err()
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

// formal: open — Validate original generation, boot identity, home and workspace provenance.
pub fn startup_open_provenance(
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

// formal: open — Emit exact attachment fields and preserve signed BSON width and refusal order.
pub fn startup_attachment(
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    provenance: &layer3_adapter::wire::v4::MutationProvenance,
) -> Result<Document, String> {
    let runtime = claim
        .sandbox
        .runtime
        .as_ref()
        .ok_or_else(|| "missing Agent startup runtime".to_string())?;
    Ok(doc! {
        "version": 1_i64,
        "runtime_id": &runtime.runtime_id,
        "provision_generation": i64::try_from(provenance.runtime.generation).map_err(|error| error.to_string())?,
        "boot_id": &provenance.runtime.boot_id,
        "rt_op_id": &proof.effect_key,
        "authority_fence": i64::try_from(proof.authority_fence).map_err(|error| error.to_string())?,
        "conversation_id": &proof.conversation_id,
        "conversation_generation": i64::try_from(proof.runtime_generation).map_err(|error| error.to_string())?,
        "stream_id": Bson::Null,
    })
}
