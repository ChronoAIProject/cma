use super::*;
use layer3_adapter::HomeVolumeRequest;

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
