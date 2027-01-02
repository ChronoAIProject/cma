//! Exact retained request identity for retries across provider implementations.
use crate::home_volume::{HomeVolumeMode, HomeVolumeRequest};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_request_equality_spec.rs");

// Rule — Compare the original volume, Sandbox, full allocation policy and optional provider scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == volume_request_equal(a, b)))]
pub fn same_volume_request(a: &HomeVolumeRequest, b: &HomeVolumeRequest) -> bool {
    a.volume_id.as_str() == b.volume_id.as_str()
        && a.sandbox_id.as_str() == b.sandbox_id.as_str()
        && a.policy.storage_class.as_str() == b.policy.storage_class.as_str()
        && a.policy.capacity_gib == b.policy.capacity_gib
        && a.policy.template_name.as_str() == b.policy.template_name.as_str()
        && a.policy.template_generation.as_str() == b.policy.template_generation.as_str()
        && matches!(
            (a.policy.mode, b.policy.mode),
            (HomeVolumeMode::LegacySnapshot, HomeVolumeMode::LegacySnapshot)
                | (HomeVolumeMode::NativeVctEmptyV1, HomeVolumeMode::NativeVctEmptyV1)
                | (HomeVolumeMode::NativeVctFullHomeV2, HomeVolumeMode::NativeVctFullHomeV2)
        )
        && match (&a.scope, &b.scope) {
            (Some(a), Some(b)) => a.as_str() == b.as_str(),
            (None, None) => true,
            _ => false,
        }
}
