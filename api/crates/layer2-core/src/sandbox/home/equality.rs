use layer3_adapter::{
    agent_sandbox::{
        retained_native_claim_matches, retained_native_cleanup_matches, retained_native_request_matches,
    },
    same_prepared_volume_receipt, same_volume_request,
};

use super::SandboxHome;
use crate::sandbox::SandboxNativePool;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("equality_spec.rs");

/// Compare the complete retained native reservation, Claim, and cleanup plan.
// Rule — Compare the exact request, optional Claim, optional ordered cleanup and cleaned flag.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures native_home_pool_equality_rule(left, right, equal)))]
pub fn same_native_home_pool(left: &SandboxNativePool, right: &SandboxNativePool) -> bool {
    left.cleaned == right.cleaned
        && retained_native_request_matches(&left.request, &right.request)
        && match (&left.claim, &right.claim) {
            (Some(left), Some(right)) => retained_native_claim_matches(left, right),
            (None, None) => true,
            _ => false,
        }
        && match (&left.cleanup, &right.cleanup) {
            (Some(left), Some(right)) => retained_native_cleanup_matches(left, right),
            (None, None) => true,
            _ => false,
        }
}

/// Preserve the complete retained Home, including historical absence.
// Rule — Compare both optional Homes, including allocation, receipt, release status and native custody.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures same_prepared_home_result(left, right, equal)))]
pub fn same_prepared_home(left: Option<&SandboxHome>, right: Option<&SandboxHome>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => {
            left.released == right.released
                && same_volume_request(&left.request, &right.request)
                && match (&left.receipt, &right.receipt) {
                    (Some(left), Some(right)) => same_prepared_volume_receipt(left, right),
                    (None, None) => true,
                    _ => false,
                }
                && match (&left.native_pool, &right.native_pool) {
                    (Some(left), Some(right)) => same_native_home_pool(left, right),
                    (None, None) => true,
                    _ => false,
                }
        }
        _ => false,
    }
}
