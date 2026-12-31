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

pub mod rules;

use rules::{
    claim_guard_matches, initial_home_read, recover_guarded_pool, select_home_record,
    ClaimGuardIdentity, HomeRecord, RecoveryOperation, RecoveryPhase,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum V2ExecutingHomeRecovery {
    Detached(Box<DetachedHomeAuthority>),
    GuardedPool(String),
}

impl CoreStore {
    // formal: core — Recover the original executing Provision Home, preferring retained Detached authority. | MongoDB majority read and BSON decoding | initial_home_read admits the read, claim_guard_matches qualifies the guard and recover_guarded_pool keeps its pool. | sandbox_storage::executing_home_recovery::rules::select_home_record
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
        match select_home_record(
            row.get_document(DETACHED_AUTHORITY).ok(),
            row.get_document(V2_CLAIM_GUARD).ok(),
        ) {
            HomeRecord::Detached(raw) => {
                let authority = bson::deserialize_from_document(raw.clone()).map_err(|_| {
                    SandboxStoreError::Corrupt("invalid v2 detached home authority".into())
                })?;
                Ok(Some(V2ExecutingHomeRecovery::Detached(Box::new(authority))))
            }
            HomeRecord::Guard(raw) => {
                let guard: V2ClaimGuardRecord = bson::deserialize_from_document(raw.clone())
                    .map_err(|_| {
                        SandboxStoreError::Corrupt("invalid v2 claim guard record".into())
                    })?;
                let qualified = guard_matches_operation(&guard, ctx);
                Ok(recover_guarded_pool(qualified, guard.pool_id)
                    .map(V2ExecutingHomeRecovery::GuardedPool))
            }
            HomeRecord::Missing => Ok(None),
        }
    }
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
