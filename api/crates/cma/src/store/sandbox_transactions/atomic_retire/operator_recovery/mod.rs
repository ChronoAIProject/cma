//! The steps that the recovery of an operator retirement takes from other owners of this store.

use std::ops::ControlFlow;

use cma_core_store::sandbox_transactions::operator_recovery::{
    OperatorRecoveryCalls, RecoveredRetirement, RetiringParent,
};
use cma_core_store::sandbox_transactions::operator_recovery_rules::{
    operator_recovery_step, RecoveryStep,
};
#[cfg(test)]
use layer2_core::sandbox::store::operator_retirement_operation_id;

use super::*;
use crate::sandbox::native_retire::{admit_retirement, RetireAdmission, RetireRequest};
use crate::store::native_retirement_action::slot_release_origin;
use crate::store::warm_pools_v2::detached_home::unbound_for_retirement;

const CALLS: OperatorRecoveryCalls = OperatorRecoveryCalls {
    admitted_lease,
    slot_release_origin,
    unbound_home: unbound_for_retirement,
};

fn admitted_lease(
    request: &RetireRequest<'_>,
    status: SandboxStatus,
    previous: Option<&ActiveOpLease>,
) -> Option<ActiveOpLease> {
    match admit_retirement(request, status, previous) {
        Ok(RetireAdmission::Seal(lease)) => Some(lease),
        Ok(RetireAdmission::Replay) | Err(_) => None,
    }
}

pub(in crate::store) async fn prepare(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    target: &RetireTarget<'_>,
    now_ms: i64,
) -> Result<ControlFlow<RetirementReceipt, PendingSeal>, ApplyError> {
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    let (parent, prefetch) =
        Parent::load_for_seal_with_claim(store, tx, target.sandbox_id, target.owner, None)
            .await?
            .ok_or_else(conflict)?;
    let lease = parent.lease.as_ref();
    match operator_recovery_step(
        lease.map(|lease| (lease.op_kind, lease.op_id.as_str(), lease.op_fence)),
        target.op_id,
        target.write_fence,
        parent.row.contains_key(SEAL),
    ) {
        RecoveryStep::Conflict => Err(conflict()),
        RecoveryStep::Replay => {
            let lease = lease.ok_or_else(conflict)?;
            let seal = Seal::read(&parent.row, target.sandbox_id, target.owner, lease)?;
            Ok(ControlFlow::Break(seal.receipt))
        }
        RecoveryStep::Prepare => prepare_unsealed(store, tx, parent, prefetch, now_ms)
            .await
            .map(ControlFlow::Continue),
    }
}

pub(super) async fn prepare_unsealed(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    parent: Parent,
    prefetch: RetirePrefetch,
    now_ms: i64,
) -> Result<PendingSeal, ApplyError> {
    let Parent {
        status,
        revision,
        lease,
        row,
        aggregate,
    } = parent;
    let parent = RetiringParent {
        status,
        revision,
        lease,
        row,
        aggregate,
    };
    let RecoveredRetirement {
        previous,
        retiring_parent,
        deferred_parent,
        receipt,
    } = store
        .core()
        .recover_operator_retirement(tx, parent, &CALLS)
        .await?;
    Ok(PendingSeal {
        previous,
        retiring_parent: Some(retiring_parent),
        deferred_parent: Some(deferred_parent),
        previous_status: SandboxStatus::Retiring,
        preceding_pause: None,
        preceding_replacement: None,
        origin: origin(&receipt, receipt.op_fence),
        receipt,
        now: retirement_time(now_ms, Duration::ZERO).map_err(ApplyError::Domain)?,
        prefetch,
    })
}

#[cfg(test)]
mod tests;
