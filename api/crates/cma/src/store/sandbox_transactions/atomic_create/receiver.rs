use super::{
    cold_allocation_dispatch_forms, MongoSandboxStore, OperationContext, Sandbox,
    SandboxStoreError, ALLOCATION_DISPATCH,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};

impl MongoSandboxStore {
    /// Cold native allocation is acquired after admission. Its dispatch marker,
    /// native Home and bound boot must agree under the same executing claim.
    pub(crate) async fn read_executing_cold_create_receiver(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<Sandbox>, SandboxStoreError> {
        if ctx.lease.op_kind != MajorOpKind::ProvisionSandbox
            || ctx.lease.phase != OpExecPhase::Executing
        {
            return Ok(None);
        }
        let expected = cold_allocation_dispatch_forms(ctx)?;
        let Some(row) = self.executing_create_row(ctx).await? else {
            return Ok(None);
        };
        if !row
            .get_document(ALLOCATION_DISPATCH)
            .is_ok_and(|marker| expected.contains(marker))
        {
            return Ok(None);
        }

        let parent = crate::store::sandboxes::read_sandbox(&row)?;
        let Some(home) = parent
            .lifecycle
            .home
            .as_deref()
            .filter(|home| !home.released)
        else {
            return Ok(None);
        };
        let (Some(pool), Some(receipt), Some(binding)) = (
            home.native_pool.as_deref(),
            home.receipt.as_ref(),
            parent.runtime.as_ref(),
        ) else {
            return Ok(None);
        };
        let (Some(claim), Some(origin)) =
            (pool.claim.as_ref(), receipt.native_authority.as_deref())
        else {
            return Ok(None);
        };
        let matches = !pool.cleaned
            && pool.cleanup.is_none()
            && home.validate(&parent.id).is_ok()
            && claim.request.runtime_generation == ctx.runtime_generation
            && claim.uid == origin.claim.uid
            && claim.name == origin.claim.name
            && claim.request == origin.claim.request
            && claim.sandbox_name == origin.claim.sandbox_name
            && binding.provision_generation == Some(ctx.runtime_generation)
            && binding.valid_boot_id();
        Ok(matches.then_some(parent))
    }
}
