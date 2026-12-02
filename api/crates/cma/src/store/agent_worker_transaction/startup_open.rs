use cma_am_mongo_primitives::guarded::GuardedWriteError;
use layer2_core::sandbox::store::{AgentStartupClaim, AgentStartupReady, SandboxStoreError};
use layer2_core::sandbox::{Agent, ResolvedAgentSkill};
use layer3_adapter::wire::v4::OpenAgentCompletePayload;
use mongodb::bson::{doc, Bson, Document};

pub(crate) const RESOLVED_SKILLS: &str = "startup_open_resolved_skills";

pub(crate) fn resolved_skills(
    row: &Document,
    agent: &Agent,
    payload: &OpenAgentCompletePayload,
    supplied: Option<&[ResolvedAgentSkill]>,
) -> Result<Vec<ResolvedAgentSkill>, SandboxStoreError> {
    let corrupt = || {
        SandboxStoreError::Corrupt(
            "Agent Open skill pin does not match its profile and payload".into(),
        )
    };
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
            .collect::<Result<Vec<_>, _>>()?,
    };
    if supplied.is_some_and(|supplied| supplied != material)
        || agent
            .work
            .resolved_skills
            .as_ref()
            .is_some_and(|existing| existing != &material)
        || material.len() != references.len()
        || material.len() != runtime_skills.len()
        || material.len() > 32
        || material.iter().zip(references).zip(runtime_skills).any(
            |((skill, reference), runtime)| {
                skill.validate().is_err()
                    || skill.source != reference.source
                    || skill.id != reference.id
                    || skill.id.as_str() != runtime.id
                    || Some(&skill.version) != runtime.version.as_ref()
                    || reference
                        .version
                        .as_ref()
                        .is_some_and(|version| version != &skill.version)
                    || skill.archive_sha256 != runtime.archive_sha256
            },
        )
    {
        return Err(corrupt());
    }
    Ok(material)
}

pub(super) fn startup_open_provenance(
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
