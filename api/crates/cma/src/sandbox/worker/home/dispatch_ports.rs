use super::*;
use crate::store::HomeDispatch;
use cma_sandbox_ops::worker::{
    cold_home_dispatch::{advance_cold_home_revision, complete_original_home_dispatch},
    home::ColdHomeStoreDispatch,
};

impl SandboxWorker {
    // formal: blocked — Plan provider preparation, recheck placement, read the Store dispatch and bind the selected receipt before publishing. | HomeVolumeStore and MongoDB | cold_home_receipt_action, accepted_home_needs_provider_check, credential_revision, cold_home_publish_result | home_worker::cold_home_dispatch_keeps_original_receipt_and_effect
    pub(super) async fn prepare_original_home(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        parent: &mut Sandbox,
        started: Instant,
    ) -> Result<(), PhaseBError> {
        let home = parent.lifecycle.home.as_deref().ok_or(PhaseBError::Fatal)?;
        require_sandbox_provider_placement(ctx)?;
        let storage = self
            .dependencies
            .adapter
            .home_volumes()
            .ok_or(PhaseBError::Fatal)?;
        let failure = |error| self.cold_home_failure(parent, ctx, error, started);
        let preparation = storage
            .plan_dispatch(&home.request, &ctx.lease.op_id)
            .await
            .map_err(failure)?;
        require_sandbox_provider_placement(ctx)?;
        let dispatch = store
            .dispatch_cold_home(ctx, &home.request)
            .await
            .map_err(|_| retry(ctx))?
            .ok_or(PhaseBError::CustodyLost)?;
        let dispatch = match dispatch {
            HomeDispatch::First => ColdHomeStoreDispatch::First,
            HomeDispatch::Observe => ColdHomeStoreDispatch::Observe,
            HomeDispatch::Accepted(ack) => ColdHomeStoreDispatch::Accepted(ack),
        };
        let (receipt, ack) = complete_original_home_dispatch(storage, dispatch, preparation)
            .await
            .map_err(failure)?;
        parent
            .lifecycle
            .home
            .as_mut()
            .ok_or(PhaseBError::Fatal)?
            .bind(receipt)
            .map_err(|_| PhaseBError::Fatal)?;
        let revision = advance_revision(parent)?;
        confirmed_dispatch(
            ctx,
            store
                .save_dispatched_home(ctx, revision, parent, ack.as_ref())
                .await,
        )
    }
}

// formal: core — Advance the original revision and timestamp with the existing wall clock. | advance_cold_home_revision
pub(super) fn advance_revision(parent: &mut Sandbox) -> Result<u64, PhaseBError> {
    advance_cold_home_revision(
        &mut parent.revision,
        &mut parent.updated_at,
        layer2_core::now_rfc3339,
    )
    .ok_or(PhaseBError::Fatal)
}
