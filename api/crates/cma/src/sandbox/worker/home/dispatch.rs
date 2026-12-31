use super::*;
use cma_core_store::create_rollback::home_dispatch::HomeDispatch;

impl SandboxWorker {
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
            .core()
            .dispatch_cold_home(ctx, &home.request)
            .await
            .map_err(|_| retry(ctx))?
            .ok_or(PhaseBError::CustodyLost)?;
        let (receipt, ack) = match (dispatch, preparation) {
            (HomeDispatch::First, preparation) => preparation.finish().await.map_err(failure)?,
            (HomeDispatch::Observe, preparation) => {
                (preparation.observed().map_err(failure)?, None)
            }
            (HomeDispatch::Accepted(ack), preparation) => {
                match preparation {
                    layer3_adapter::HomePreparation::Existing(current)
                        if current == ack.home().receipt => {}
                    _ => storage.verify(ack.home()).await.map_err(failure)?,
                }
                (ack.home().receipt.clone(), Some(*ack))
            }
        };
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
                .core()
                .save_dispatched_home(
                    ctx,
                    revision,
                    parent,
                    ack.as_ref(),
                    crate::store::sandbox_replacement_fields,
                )
                .await,
        )
    }
}

pub(super) fn advance_revision(parent: &mut Sandbox) -> Result<u64, PhaseBError> {
    let revision = parent.revision;
    parent.revision = revision.checked_add(1).ok_or(PhaseBError::Fatal)?;
    parent.updated_at = parent.updated_at.clone().max(layer2_core::now_rfc3339());
    Ok(revision)
}
