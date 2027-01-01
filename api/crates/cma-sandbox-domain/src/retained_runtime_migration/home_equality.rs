use cma_runtime_wire::{
    home_request_equality::{same_volume_receipt, same_volume_request, RetainedHomeRequest},
    home_volume::HomeVolumeAttachment,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_equality_spec.rs");

/// Match the original Home allocation and its complete retained receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures migration_home_equality_rule(left, right, result)))]
pub fn same_migration_home<Request: RetainedHomeRequest>(
    left: &HomeVolumeAttachment<Request>,
    right: &HomeVolumeAttachment<Request>,
) -> bool {
    same_volume_request(&left.request, &right.request)
        && same_volume_receipt(&left.receipt, &right.receipt)
}
