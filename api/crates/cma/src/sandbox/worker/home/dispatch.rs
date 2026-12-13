use super::*;

impl SandboxWorker {
    pub(super) async fn prepare_original_home(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        parent: &mut Sandbox,
        started: Instant,
    ) -> Result<bool, PhaseBError> {
        let home = parent.lifecycle.home.as_deref().ok_or(PhaseBError::Fatal)?;
        let first = store
            .dispatch_cold_home(ctx, &home.request)
            .await
            .map_err(|_| retry(ctx))?
            .ok_or(PhaseBError::CustodyLost)?;
        if !first {
            return Ok(false);
        }
        require_sandbox_provider_placement(ctx)?;
        let storage = self
            .dependencies
            .adapter
            .home_volumes()
            .ok_or(PhaseBError::Fatal)?;
        let (receipt, ack) = storage
            .prepare_dispatched(&home.request, &ctx.lease.op_id)
            .await
            .map_err(|error| self.cold_home_failure(parent, ctx, error, started))?;
        if let Some(ack) = ack {
            if ack.home().receipt != receipt {
                return Err(PhaseBError::Fatal);
            }
            store
                .retain_home_ack(ctx, &home.request, &ack)
                .await
                .map_err(|_| retry(ctx))?;
        }
        parent
            .lifecycle
            .home
            .as_mut()
            .ok_or(PhaseBError::Fatal)?
            .bind(receipt)
            .map_err(|_| PhaseBError::Fatal)?;
        save_progress(store, ctx, parent, None).await?;
        Ok(true)
    }
}
