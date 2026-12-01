use cma_am_mongo_primitives::guarded::GuardedWriteError;
use layer2_core::sandbox::store::{AgentStartupClaim, AgentStartupReady};
use mongodb::bson::{doc, Bson, Document};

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
