use super::*;
use layer2_core::sandbox::SandboxHome;
use layer3_adapter::{AdapterError, HomeVolumeRequest, SandboxAdapter};

pub(super) async fn recover_dispatched_home(
    adapter: &dyn SandboxAdapter,
    home: &SandboxHome,
) -> layer3_adapter::Result<SandboxHome> {
    let storage = adapter.home_volumes().ok_or_else(|| {
        AdapterError::Unsupported("durable home storage is not configured".into())
    })?;
    // An admitted request may have succeeded before its acknowledgement was
    // lost. Only the exact Home already visible to the provider can be bound.
    let inventory = storage.inventory().await?;
    let mut matches = inventory.into_iter().filter(|entry| {
        entry.request.sandbox_id == home.request.sandbox_id
            && entry.request.volume_id == home.request.volume_id
    });
    let entry = matches.next().ok_or_else(|| {
        AdapterError::Unavailable("original dispatched Home is not observable yet".into())
    })?;
    if entry.request != home.request || matches.next().is_some() {
        return Err(AdapterError::Rejected(
            "dispatched Home authority changed".into(),
        ));
    }
    storage.verify(&entry).await?;
    let mut recovered = home.clone();
    recovered
        .bind(entry.receipt)
        .map_err(|error| AdapterError::Rejected(error.to_string()))?;
    Ok(recovered)
}

impl SandboxWorker {
    pub(super) async fn require_create_spending(
        &self,
        ctx: &OperationContext,
        parent: &Sandbox,
    ) -> Result<(), PhaseBError> {
        self.funding
            .require_spending(parent, SpendingAction::CreateSandbox)
            .await
            .map_err(|error| create_funding_error(ctx, error))
    }

    pub(in crate::sandbox) async fn require_unrecorded_home_spending(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        parent: &Sandbox,
        request: &HomeVolumeRequest,
    ) -> Result<bool, PhaseBError> {
        if !self.funding.checks_current_spending() {
            return Ok(false);
        }
        let recorded = store
            .recorded_cold_home_dispatch(ctx, request)
            .await
            .map_err(|error| match error {
                SandboxStoreError::Conflict => PhaseBError::CustodyLost,
                _ => retry(ctx),
            })?;
        if !recorded {
            self.require_create_spending(ctx, parent).await?;
        }
        Ok(recorded)
    }

    pub(super) async fn require_unrecorded_claim_spending(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        parent: &Sandbox,
        journaled: bool,
    ) -> Result<(), PhaseBError> {
        if self.funding.checks_current_spending()
            && (!journaled
                || !store
                    .recorded_cold_claim_post(ctx)
                    .await
                    .map_err(|error| provider_failure(ctx, error))?)
        {
            self.require_create_spending(ctx, parent).await?;
        }
        Ok(())
    }
}
