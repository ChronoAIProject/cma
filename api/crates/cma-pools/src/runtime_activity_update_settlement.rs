//! Settlement observed for a Sandbox image-update operation.

use cma_sandbox_domain::{status::SandboxStatus, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_activity_update_settlement_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RuntimeActivityUpdateLease<'a> {
    pub phase: OpExecPhase,
    pub operation_id: &'a str,
    pub fence: u64,
    pub originating_fence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RuntimeActivityUpdateReceipt<'a> {
    pub committed_phase: Option<OpExecPhase>,
    pub terminal_fence: Option<u64>,
    pub target_operation_id: Option<&'a str>,
    pub target_originating_fence: Option<u64>,
    pub result_originating_fence: Option<u64>,
    pub target_image: Option<&'a str>,
    pub result_image: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(phase =>
    ensures runtime_activity_update_phase_rule(status, rollback, phase),
))]
pub fn runtime_activity_update_phase(
    status: SandboxStatus,
    rollback: Option<bool>,
) -> Option<OpExecPhase> {
    match (status, rollback) {
        (SandboxStatus::Active, Some(false)) => Some(OpExecPhase::Executing),
        (SandboxStatus::Active | SandboxStatus::Paused, Some(true)) => {
            Some(OpExecPhase::FencingRollback)
        }
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(settled =>
    ensures runtime_activity_update_receipt_rule(phase, lease, receipt, settled),
))]
pub fn runtime_activity_update_receipt_matches(
    phase: OpExecPhase,
    lease: &RuntimeActivityUpdateLease<'_>,
    receipt: &RuntimeActivityUpdateReceipt<'_>,
) -> bool {
    let phases_agree = matches!(
        (phase, lease.phase, receipt.committed_phase),
        (
            OpExecPhase::Executing,
            OpExecPhase::Executing,
            Some(OpExecPhase::Executing)
        ) | (
            OpExecPhase::FencingRollback,
            OpExecPhase::FencingRollback,
            Some(OpExecPhase::FencingRollback)
        )
    );
    if !phases_agree {
        return false;
    }
    let (Some(terminal), Some(target_origin), Some(result_origin)) = (
        receipt.terminal_fence,
        receipt.target_originating_fence,
        receipt.result_originating_fence,
    ) else {
        return false;
    };
    if terminal != lease.fence
        || target_origin != lease.originating_fence
        || result_origin != lease.originating_fence
    {
        return false;
    }
    let Some(operation_id) = receipt.target_operation_id else {
        return false;
    };
    if operation_id != lease.operation_id {
        return false;
    }
    match (receipt.target_image, receipt.result_image) {
        (Some(target), Some(result)) => target == result,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(settled =>
    ensures runtime_activity_update_settlement_rule(status, rollback, lease, receipt, settled),
))]
pub fn runtime_activity_update_settled(
    status: SandboxStatus,
    rollback: Option<bool>,
    lease: &RuntimeActivityUpdateLease<'_>,
    receipt: &RuntimeActivityUpdateReceipt<'_>,
) -> bool {
    match runtime_activity_update_phase(status, rollback) {
        Some(phase) => runtime_activity_update_receipt_matches(phase, lease, receipt),
        None => false,
    }
}
