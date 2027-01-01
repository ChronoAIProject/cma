use cma_sandbox_ops::lifecycle_cancel_rules::{
    lifecycle_cancel_admission, lifecycle_cancel_settlement,
    LifecycleCancelAdmission, LifecycleCancelSettlement,
};
use vstd::prelude::*;

verus! {

pub fn check_lifecycle_cancel_admission_rule() {
    let none = lifecycle_cancel_admission(None);
    let disabled = lifecycle_cancel_admission(Some(false));
    let enabled = lifecycle_cancel_admission(Some(true));
    assert(none is MissingFence && disabled is Unavailable && enabled is Cancel); // checks lifecycle_cancel_admission_rule with check_lifecycle_cancel_admission_rule in lifecycle_readiness::cancellation_requires_original_fence_and_readback
}

pub fn check_lifecycle_cancel_settlement_rule() {
    let confirmed = lifecycle_cancel_settlement(Ok::<_, u8>(true));
    let allocated = lifecycle_cancel_settlement(Ok::<_, u8>(false));
    let failed = lifecycle_cancel_settlement(Err(1u8));
    assert(confirmed is ReadBack && allocated is AllocationStarted && failed is Unavailable); // checks lifecycle_cancel_settlement_rule with check_lifecycle_cancel_settlement_rule in lifecycle_readiness::cancellation_requires_original_fence_and_readback
}

}
