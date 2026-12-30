//! Read the exact current Create operation's retained Home authority.

use super::operation_readback::live_sandbox_phase_filter;
use crate::{
    create_rollback::{
        terminal_receipt::DETACHED_AUTHORITY, DetachedHomeAuthority, V2ClaimGuardRecord,
        V2_CLAIM_GUARD,
    },
    CoreStore,
};
use cma_operation_runner::fenced_timeout::OperationContext;
use layer2_core::sandbox::{
    lifecycle::{MajorOpKind, OpExecPhase},
    store::SandboxStoreError,
};
use mongodb::{
    bson::{self, doc},
    options::ReadConcern,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum V2ExecutingHomeRecovery {
    Detached(Box<DetachedHomeAuthority>),
    GuardedPool(String),
}

impl CoreStore {
    // formal: open — Prefer retained Detached authority and otherwise recover only the same operation's four-field claim guard. | cold_home_reply_loss_recovers_the_original_scoped_allocation
    pub async fn read_executing_v2_home_recovery(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<V2ExecutingHomeRecovery>, SandboxStoreError> {
        if ctx.lease.op_kind != MajorOpKind::ProvisionSandbox
            || ctx.lease.phase != OpExecPhase::Executing
        {
            return Ok(None);
        }
        let phase = live_sandbox_phase_filter("provisioning", ctx)?;
        let Some(row) = self
            .sandboxes()
            .find_one(phase)
            .projection(doc! { DETACHED_AUTHORITY: 1, V2_CLAIM_GUARD: 1 })
            .read_concern(ReadConcern::majority())
            .max_time(std::time::Duration::from_secs(2))
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        else {
            return Ok(None);
        };
        if let Ok(raw_authority) = row.get_document(DETACHED_AUTHORITY) {
            let authority =
                bson::deserialize_from_document(raw_authority.clone()).map_err(|_| {
                    SandboxStoreError::Corrupt("invalid v2 detached home authority".into())
                })?;
            return Ok(Some(V2ExecutingHomeRecovery::Detached(Box::new(authority))));
        }
        if let Ok(raw_guard) = row.get_document(V2_CLAIM_GUARD) {
            let guard: V2ClaimGuardRecord = bson::deserialize_from_document(raw_guard.clone())
                .map_err(|_| SandboxStoreError::Corrupt("invalid v2 claim guard record".into()))?;
            if guard.op_id == ctx.lease.op_id
                && guard.origin_fence == ctx.lease.originating_fence()
                && guard.runtime_generation == ctx.runtime_generation
                && guard.claim_key == ctx.keys().pool_claim_lease_key().as_str()
            {
                return Ok(Some(V2ExecutingHomeRecovery::GuardedPool(guard.pool_id)));
            }
        }
        Ok(None)
    }
}
