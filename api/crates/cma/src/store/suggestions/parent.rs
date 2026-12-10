use super::*;
use cma_am_mongo_primitives::guarded::{
    side_write_with_generation_where, RuntimeGenerationField, TransitionOutcome,
};
use context::ContextError;
use layer2_core::sandbox::Sandbox;

pub(super) async fn fence(
    store: &MongoSandboxStore,
    work: &SuggestionWork,
    parent: &Sandbox,
    session: &mut ClientSession,
) -> Result<bool, ContextError> {
    let revision =
        i64::try_from(parent.revision).map_err(|error| ContextError::Domain(unavailable(error)))?;
    let generation = parent
        .runtime
        .as_ref()
        .and_then(|runtime| runtime.provision_generation)
        .ok_or_else(|| ContextError::Domain(unavailable("suggestion has no Sandbox generation")))?;
    let result = side_write_with_generation_where(
        &store.sandboxes,
        session,
        parent.id.as_str(),
        RuntimeGenerationField::SandboxProvision,
        generation,
        doc! {
            "record.id":parent.id.as_str(),
            "document_schema_version":crate::store::work_schema::versions(),
            "owner":work.owner.as_str(), "record.owner":work.owner.as_str(),
            "status":"active", "record.status":"active",
            "revision":revision, "record.revision":revision,
            "ledger_maintenance":{"$exists":false},
            "channel_reuse_cleanup_execution":{"$exists":false},
        },
        doc! {"$inc": {"suggestion_completion_fence": 1_i64}},
    )
    .await
    .map_err(context::guard_error)?;
    Ok(result == TransitionOutcome::Applied)
}
