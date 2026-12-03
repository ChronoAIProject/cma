use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::sandbox_admission::atomic_create::{
    cold_allocation_dispatch, cold_allocation_dispatch_forms,
};
use crate::store::work_schema::sandbox_phase_filter;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, Document};
use mongodb::options::ReadConcern;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ColdAllocation {
    Undispatched,
    Recorded,
}

impl MongoSandboxStore {
    /// Qualify the exact cold operation for its first provider dispatch or undispatched rollback.
    pub(crate) async fn confirm_unbound_cold_create(
        &self,
        ctx: &OperationContext,
    ) -> Result<bool, SandboxStoreError> {
        if ctx.lease.phase == OpExecPhase::FencingRollback {
            if ctx.owner_epoch == 0 || cold_allocation_dispatch(ctx).is_err() {
                return Ok(false);
            }
            return self.confirm_undispatched_create_rollback(ctx).await;
        }
        Ok(self.read_unbound_cold_allocation(ctx).await? == Some(ColdAllocation::Undispatched))
    }

    /// Enter provider reconciliation for an exact recorded allocation while the executing claim lives.
    pub(crate) async fn confirm_recorded_cold_allocation(
        &self,
        ctx: &OperationContext,
    ) -> Result<bool, SandboxStoreError> {
        Ok(self.read_unbound_cold_allocation(ctx).await? == Some(ColdAllocation::Recorded))
    }

    async fn read_unbound_cold_allocation(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<ColdAllocation>, SandboxStoreError> {
        if ctx.owner_epoch == 0 || ctx.lease.phase != OpExecPhase::Executing {
            return Ok(None);
        }
        let markers = match cold_allocation_dispatch_forms(ctx) {
            Ok(marker) => marker,
            Err(SandboxStoreError::InvalidTransaction(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        let authority = sandbox_phase_filter("provisioning", ctx, OpExecPhase::Executing, true)?;
        let Some(row) = self
            .sandboxes
            .find_one(doc! { "$and": [
                authority,
                { "$expr": { "$in": [{ "$type": "$record.runtime" }, ["missing", "null"]] } },
            ] })
            .projection(doc! { "op_create_allocation_dispatch": 1 })
            .read_concern(ReadConcern::majority())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        else {
            return Ok(None);
        };
        qualify_marker(&row, &markers).map(Some)
    }
}

fn qualify_marker(
    row: &Document,
    expected: &[Document; 2],
) -> Result<ColdAllocation, SandboxStoreError> {
    match row.get("op_create_allocation_dispatch") {
        None => Ok(ColdAllocation::Undispatched),
        Some(marker)
            if marker
                .as_document()
                .is_some_and(|marker| expected.contains(marker)) =>
        {
            Ok(ColdAllocation::Recorded)
        }
        Some(_) => Err(SandboxStoreError::Corrupt(
            "create allocation dispatch identity changed".into(),
        )),
    }
}
