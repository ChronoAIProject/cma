//! Which image a new lane starts with, and when the size of its default pool may change by itself.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::warm_pool::MAX_TARGET_REPLICAS;
use cma_types::nonblank;

#[cfg(verus_keep_ghost)]
include!("lane_default_spec.rs");

/// Rule — A new lane starts with the image as it was given. An image of white space only counts as none.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures first_image_rule(image, r)))]
pub fn first_image(image: Option<&str>) -> Option<&str> {
    match image {
        Some(text) if nonblank(text) => Some(text),
        _ => None,
    }
}

/// Rule — A new size needs a pool and stays within the limit.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures retarget_request_rule(pool, replicas, r)))]
pub fn retarget_request_valid(pool: &str, replicas: u32) -> bool {
    !pool.is_empty() && replicas <= MAX_TARGET_REPLICAS
}

/// Rule — A size that an operator has chosen changes only through an operator.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures retarget_keeps_operator_rule(operator, replicas, r)))]
pub fn retarget_keeps_operator(operator: Option<u32>, replicas: u32) -> bool {
    match operator {
        None => true,
        Some(chosen) => chosen == replicas,
    }
}
