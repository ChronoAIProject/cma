use super::*;
use cma_am_mongo_primitives::guarded::{
    side_write_with_generation_where, RuntimeGenerationField, TransitionOutcome,
};
use cma_core_store::suggestions::{parent::ParentFenceInput, rules::ParentFenceRefusal};
use context::ContextError;
use layer2_core::sandbox::Sandbox;

impl From<ParentFenceRefusal> for ContextError {
    // formal: no decision — Preserve the fixed storage-unavailable boundary error.
    fn from(refusal: ParentFenceRefusal) -> Self {
        Self::Domain(unavailable(refusal))
    }
}

// formal: blocked — The MongoDB guarded-write primitive applies Core Store's exact parent fence in the existing completion transaction. | suggestions::rules::suggestion_parent_fence
pub(super) async fn fence(
    store: &MongoSandboxStore,
    work: &SuggestionWork,
    parent: &Sandbox,
    session: &mut ClientSession,
) -> Result<bool, ContextError> {
    store
        .core()
        .fence_suggestion_parent(
            ParentFenceInput {
                sandbox: parent.id.as_str(),
                owner: work.owner.as_str(),
                revision: parent.revision,
                generation: parent
                    .runtime
                    .as_ref()
                    .and_then(|runtime| runtime.provision_generation),
                versions: crate::store::work_schema::versions(),
            },
            session,
            async |collection, session, fence| {
                let result = side_write_with_generation_where(
                    &collection,
                    session,
                    fence.sandbox,
                    RuntimeGenerationField::SandboxProvision,
                    fence.generation,
                    fence.predicate,
                    fence.update,
                )
                .await
                .map_err(context::guard_error)?;
                Ok(result == TransitionOutcome::Applied)
            },
        )
        .await
}
