//! The steps that the recovery of an operator retirement takes from other owners of this store.

use std::ops::ControlFlow;

use cma_core_store::sandbox_transactions::operator_recovery::OperatorRecoveryCalls;
use cma_core_store::sandbox_transactions::operator_recovery_rules::{
    operator_recovery_step, RecoveryStep,
};
use cma_core_store::sandbox_transactions::retirement_admission::PendingRetirement;
#[cfg(test)]
use layer2_core::sandbox::store::operator_retirement_operation_id;

use super::admission_calls::{self, seal_pending};
use super::*;
use crate::sandbox::native_retire::{
    admit_retirement, RetireAdmission, RetireRequest, RetirementOutcome,
};
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::native_retirement_action::slot_release_origin;
use crate::store::warm_pools_v2::detached_home::unbound_for_retirement;

pub(super) const CALLS: OperatorRecoveryCalls = OperatorRecoveryCalls {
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

/// Seal the retirement that an operator admitted, or return the receipt that its seal has.
pub(in crate::store) async fn seal_operator_admission(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    target: &RetireTarget<'_>,
    now_ms: i64,
) -> Result<RetirementOutcome, ApplyError> {
    let pending = match prepare(store, scope.session(), target, now_ms).await? {
        ControlFlow::Break(receipt) => return Ok(RetirementOutcome::Replayed(receipt)),
        ControlFlow::Continue(pending) => pending,
    };
    let member = store.agent_manager_instance().ok_or(ApplyError::Domain(
        SandboxStoreError::InvalidTransaction("retirement worker has no manager identity"),
    ))?;
    seal_pending(store, scope, pending, now_ms, member, None)
        .await
        .map(|sealed| sealed.outcome)
}

pub(in crate::store) async fn prepare(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    target: &RetireTarget<'_>,
    now_ms: i64,
) -> Result<ControlFlow<RetirementReceipt, PendingRetirement>, ApplyError> {
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    let (parent, prefetch) = load_for_seal(store, tx, target.sandbox_id, target.owner, None)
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
        RecoveryStep::Prepare => store
            .core()
            .complete_operator_admission(tx, (parent, prefetch), now_ms, &admission_calls::CALLS)
            .await
            .map(ControlFlow::Continue),
    }
}

#[cfg(test)]
mod tests;
