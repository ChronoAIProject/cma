//! Persisted Agent startup Open observations and replay codecs.
use crate::startup_open_rules::{
    startup_attachment_fields, startup_checkout_failure_fields, startup_checkout_lease_allowed,
    startup_checkout_refusal_matches, startup_command_origin_valid, startup_legacy_skill_count,
    startup_legacy_skill_fields, startup_open_target_matches, startup_pin_replays,
    startup_record_skill, startup_retained_bson_matches, startup_runtime_provenance,
    startup_skill_archives_match, startup_skill_count_matches, startup_skill_failure_fields,
    startup_skill_material, startup_skill_pin_accepted, StartupAttachmentError, StartupOpenTarget,
    StartupSkillArchive, StartupSkillDisposition,
};
use crate::stored_value::{document, readable, StoredNull};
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
    // formal: core — Map the stored Serde variant to its exact typed failure. | StartupSkillFailure and TypedFailure | Project the original Serde tag and copy the class and detail returned by the rule. | startup_open_rules::startup_skill_failure_fields
    pub fn public_failure(self) -> TypedFailure {
        let disposition = match self {
            Self::Invalid => StartupSkillDisposition::Invalid,
            Self::Missing => StartupSkillDisposition::Missing,
            Self::NotFound => StartupSkillDisposition::NotFound,
        };
        let (class, detail) = startup_skill_failure_fields(disposition);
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
    // formal: core — Derive the exact startup rollback effect key and qualify the retained refusal. | ActiveOpLease and deterministic effect key | Project the lease tags into startup_checkout_lease_allowed before deriving the supervisor effect key. | startup_open_rules::startup_checkout_refusal_matches
    pub fn matches_open(&self, lease: &ActiveOpLease, resource_id: &str) -> bool {
        let expected = startup_checkout_lease_allowed(
            lease.op_kind == MajorOpKind::StartAgent,
            lease.phase == OpExecPhase::FencingRollback,
        )
        .then(|| {
            lease
                .effect_keys(resource_id)
                .supervisor_operation_key("open_agent_complete")
        });
        startup_checkout_refusal_matches(
            expected.as_ref().map(|key| key.as_str()),
            &self.effect_key,
            self.request_sha256.as_bytes(),
            &self.detail,
        )
    }

    // formal: core — Format the exact retained checkout refusal fields. | Rust format and TypedFailure | Format the policy class and concatenate its fixed prefix with the retained detail. | startup_open_rules::startup_checkout_failure_fields
    pub fn failure(&self) -> TypedFailure {
        let (class, prefix, detail) = startup_checkout_failure_fields(&self.detail);
        TypedFailure {
            class: class.into(),
            detail: format!("{prefix}{detail}"),
        }
    }
}

/// The command keeps its original admission identity across a Worktree replacement.
// formal: core — Retain the original admission identity during Worktree recovery. | Agent recovery policy, BSON and deterministic key tree | Read the original operation and BSON Int64 fence only for the recovery startup recognized by the domain. | startup_open_rules::startup_command_origin_valid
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
        if !startup_command_origin_valid(operation, fence, lease.originating_fence()) {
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

// formal: no decision — Wrap the supplied cause with the fixed corrupt command-origin prefix.
fn invalid_command_origin(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Corrupt(format!("Invalid startup command origin: {error}"))
}

// formal: core — Read record.work.resolved_skills and preserve every non-null value. | BSON Document | Use cma_core_store::stored_value::rules::readable at both parent documents before applying the original Null selection. | startup_open_rules::startup_record_skill
pub fn record_skills(row: &Document) -> Result<Option<&Bson>, SandboxStoreError> {
    let null = StoredNull::IsMalformed;
    let corrupt =
        |field| SandboxStoreError::Corrupt(format!("Invalid startup skill field {field}"));
    let record = readable(document(row.get("record"), null), corrupt("record"))?;
    let work = readable(
        document(record.and_then(|record| record.get("work")), null),
        corrupt("record.work"),
    )?;
    Ok(startup_record_skill(
        work.and_then(|work| work.get("resolved_skills")),
        |value| matches!(value, Bson::Null),
    ))
}

// formal: core — Match the original authority, stored pin and exact runtime resources before replay. | BSON, OpenAgentCompletePayload and caller policy | Decode before comparing the freshly encoded evidence through startup_retained_bson_matches and checking the target. Each answer is asked only after the one before it holds. | startup_open_rules::startup_pin_replays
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
        startup_open_provenance(claim)?,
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
    let provenance = startup_retained_bson_matches(
        row.get("startup_open_provenance"),
        &record_bson(&provenance).map_err(SandboxStoreError::Corrupt)?,
        |observed, expected| observed == expected,
    );
    startup_pin_replays(
        provenance,
        || {
            Ok(startup_retained_bson_matches(
                Some(pinned),
                &record_bson(skills).map_err(SandboxStoreError::Corrupt)?,
                |observed, expected| observed == expected,
            ))
        },
        || {
            startup_open_target_matches(
                StartupOpenTarget {
                    effect: expected_key.as_str(),
                    agent: claim.agent.id.as_str(),
                    workspace: &claim.workspace.name,
                    worktree: &claim.worktree.name,
                    base: claim.workspace.resolved_commit.as_deref(),
                },
                StartupOpenTarget {
                    effect: &payload.rt_op_id,
                    agent: payload.resources.agent_id.as_str(),
                    workspace: &payload.resources.worktree.workspace,
                    worktree: &payload.resources.worktree.name,
                    base: Some(&payload.resources.base),
                },
            )
        },
        || resolved_skills(row, current, &payload, None, validate_selection),
    )
}

// formal: core — Retain pin precedence, profile selection and exact runtime skills. | BSON, SkillRef, ResolvedAgentSkill and caller policy | Decode and reconstruct with the legacy count and field rules. Verify material agreement, caller policy, equal counts and ordered archive identity. startup_skill_material selects the pin. | startup_open_rules::startup_skill_pin_accepted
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
    let retained = agent.work.resolved_skills.as_deref();
    let material = match startup_skill_material(pinned.as_deref(), supplied, retained) {
        Some(material) => material.to_vec(),
        // Earlier Open pins retained archive identity but omitted the catalog
        // display name. Reuse the pinned archive on replay.
        None => (0..startup_legacy_skill_count(references.len(), runtime_skills.len()))
            .map(|index| {
                let reference = &references[index];
                let runtime = &runtime_skills[index];
                let fields = startup_legacy_skill_fields(
                    reference.source,
                    &reference.id,
                    runtime.version.as_deref(),
                    &runtime.archive_sha256,
                )
                .ok_or_else(corrupt)?;
                Ok(ResolvedAgentSkill {
                    source: fields.source,
                    id: fields.id.clone(),
                    name: fields.name.map(str::to_owned),
                    version: fields.version.into(),
                    archive_sha256: fields.archive_sha256.into(),
                })
            })
            .collect::<Result<Vec<_>, SandboxStoreError>>()?,
    };
    let archives = || {
        if !startup_skill_count_matches(material.len(), runtime_skills.len()) {
            return false;
        }
        let selected: Vec<_> = material
            .iter()
            .map(|skill| StartupSkillArchive {
                id: skill.id.as_str(),
                version: Some(&skill.version),
                archive_sha256: &skill.archive_sha256,
            })
            .collect();
        let runtime: Vec<_> = runtime_skills
            .iter()
            .map(|skill| StartupSkillArchive {
                id: &skill.id,
                version: skill.version.as_deref(),
                archive_sha256: &skill.archive_sha256,
            })
            .collect();
        startup_skill_archives_match(&selected, &runtime)
    };
    if !startup_skill_pin_accepted(
        supplied,
        retained,
        &material,
        |left, right| left == right,
        || validate_selection(references, &material),
        archives,
    ) {
        return Err(corrupt());
    }
    Ok(material)
}

// formal: core — Validate the retained generation, boot and Home before recording provenance. | RuntimeBinding, HomeVolumeAttachment and wire provenance | Qualify the runtime before resolving Home identity and copy the original fence, Sandbox and Workspace. | startup_open_rules::startup_runtime_provenance
pub fn startup_open_provenance(
    claim: &AgentStartupClaim,
) -> Result<Option<layer3_adapter::wire::v4::MutationProvenance>, SandboxStoreError> {
    use layer3_adapter::wire::v4::{MutationProvenance, RuntimeIdentity};
    let Some(runtime) = claim.sandbox.runtime.as_ref() else {
        return Ok(None);
    };
    let Some(boot_id) = runtime.boot_id.as_deref() else {
        return Ok(None);
    };
    let Some(generation) =
        startup_runtime_provenance(runtime.provision_generation, boot_id.as_bytes())
    else {
        return Ok(None);
    };
    let Some(home) = claim
        .sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
    else {
        return Ok(None);
    };
    let home_identity = home
        .identity()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(Some(MutationProvenance {
        originating_fence: claim.lease.originating_fence(),
        runtime: RuntimeIdentity {
            sandbox_id: claim.sandbox.id.to_string(),
            generation,
            home_identity,
            boot_id: boot_id.into(),
        },
        workspace_id: Some(claim.workspace.id.to_string()),
    }))
}

// formal: core — Encode the checked attachment fields and preserve BSON width and refusal order. | BSON Document and TryFromIntError | Encode the signed values in the retained field order, with Int64 version and null stream ID. | startup_open_rules::startup_attachment_fields
pub fn startup_attachment(
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    provenance: &layer3_adapter::wire::v4::MutationProvenance,
) -> Result<Document, String> {
    let fields = startup_attachment_fields(
        claim
            .sandbox
            .runtime
            .as_ref()
            .map(|runtime| runtime.runtime_id.as_str()),
        provenance.runtime.generation,
        &provenance.runtime.boot_id,
        &proof.effect_key,
        proof.authority_fence,
        &proof.conversation_id,
        proof.runtime_generation,
    )
    .map_err(|error| match error {
        StartupAttachmentError::MissingRuntime => "missing Agent startup runtime".into(),
        StartupAttachmentError::Unsigned(value) => i64::try_from(value)
            .expect_err("attachment rule refuses only values outside BSON Int64")
            .to_string(),
    })?;
    Ok(doc! {
        "version": 1_i64,
        "runtime_id": fields.runtime_id,
        "provision_generation": fields.generation,
        "boot_id": fields.boot_id,
        "rt_op_id": fields.effect_key,
        "authority_fence": fields.authority_fence,
        "conversation_id": fields.conversation_id,
        "conversation_generation": fields.conversation_generation,
        "stream_id": Bson::Null,
    })
}
