//! Read the exact current Create operation's retained Home authority.

use super::operation_readback::live_sandbox_phase_filter;
use crate::{
    create_rollback::{
        terminal_receipt::DETACHED_AUTHORITY, DetachedHomeAuthority, V2ClaimGuardRecord,
        V2_CLAIM_GUARD,
    },
    stored_value::{document, StoredNull},
    CoreStore,
};
use cma_operation_runner::fenced_timeout::OperationContext;
use layer2_core::sandbox::{
    lifecycle::{MajorOpKind, OpExecPhase},
    store::SandboxStoreError,
};
use mongodb::{
    bson::{self, doc, Document},
    options::ReadConcern,
};

pub mod rules;

use rules::{
    claim_guard_matches, initial_home_read, readable_home_record, recover_guarded_pool,
    ClaimGuardIdentity, HomeRecord, RecoveryOperation, RecoveryPhase,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum V2ExecutingHomeRecovery {
    Detached(Box<DetachedHomeAuthority>),
    GuardedPool(String),
}

impl CoreStore {
    // formal: core — Read the retained Home only for the executing Provision operation. | MongoDB majority read | The phase plan selects the row and retained_home judges it. | sandbox_storage::executing_home_recovery::rules::initial_home_read
    pub async fn read_executing_v2_home_recovery(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<V2ExecutingHomeRecovery>, SandboxStoreError> {
        let kind = match ctx.lease.op_kind {
            MajorOpKind::ProvisionSandbox => RecoveryOperation::Provision,
            _ => RecoveryOperation::Other,
        };
        let phase = match ctx.lease.phase {
            OpExecPhase::Executing => RecoveryPhase::Executing,
            _ => RecoveryPhase::Other,
        };
        if !initial_home_read(kind, phase) {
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
        retained_home(&row, ctx)
    }
}

// formal: core — Prefer the retained Detached authority over the claim guard and report absence. | BSON decoding | A record that cannot be read is corrupt. guarded_pool judges the claim guard. | sandbox_storage::executing_home_recovery::rules::readable_home_record
fn retained_home(
    row: &Document,
    ctx: &OperationContext,
) -> Result<Option<V2ExecutingHomeRecovery>, SandboxStoreError> {
    let detached = document(row.get(DETACHED_AUTHORITY), StoredNull::IsMalformed);
    let guard = document(row.get(V2_CLAIM_GUARD), StoredNull::IsMalformed);
    let record = readable_home_record(detached, guard)
        .map_err(|()| SandboxStoreError::Corrupt("invalid v2 home recovery record".into()))?;
    match record {
        HomeRecord::Detached(raw) => {
            let authority = bson::deserialize_from_document(raw.clone()).map_err(|_| {
                SandboxStoreError::Corrupt("invalid v2 detached home authority".into())
            })?;
            Ok(Some(V2ExecutingHomeRecovery::Detached(Box::new(authority))))
        }
        HomeRecord::Guard(raw) => {
            let guard = bson::deserialize_from_document(raw.clone())
                .map_err(|_| SandboxStoreError::Corrupt("invalid v2 claim guard record".into()))?;
            Ok(guarded_pool(guard, ctx).map(V2ExecutingHomeRecovery::GuardedPool))
        }
        HomeRecord::Missing => Ok(None),
    }
}

// formal: core — Return the pool of the claim guard only when it belongs to this operation. | sandbox_storage::executing_home_recovery::rules::recover_guarded_pool
fn guarded_pool(guard: V2ClaimGuardRecord, ctx: &OperationContext) -> Option<String> {
    let qualified = guard_matches_operation(&guard, ctx);
    recover_guarded_pool(qualified, guard.pool_id)
}

/// Use the allocation key and lease's originating fence for both recovery paths.
// formal: core — Bind the stored claim guard to the exact Create operation. | Runner OperationContext and derived allocation key | Project the original operation identity and the four retained claim guard fields. | sandbox_storage::executing_home_recovery::rules::claim_guard_matches
pub fn guard_matches_operation(guard: &V2ClaimGuardRecord, context: &OperationContext) -> bool {
    let claim_key = context.keys().pool_claim_lease_key();
    claim_guard_matches(
        ClaimGuardIdentity {
            operation_id: &guard.op_id,
            origin_fence: guard.origin_fence,
            runtime_generation: guard.runtime_generation,
            claim_key: &guard.claim_key,
        },
        ClaimGuardIdentity {
            operation_id: &context.lease.op_id,
            origin_fence: context.lease.originating_fence(),
            runtime_generation: context.runtime_generation,
            claim_key: claim_key.as_str(),
        },
    )
}
