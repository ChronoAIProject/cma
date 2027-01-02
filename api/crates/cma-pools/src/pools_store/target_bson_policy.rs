//! Plain interpretation of target BSON fields used by the pool store.

use cma_kit_mongo::integer::signed_value;

use crate::warm_pool::{WarmPoolMode, WarmPoolStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("target_bson_policy_spec.rs");

/// Rule — Admit only the three existing stored target modes.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures stored_target_mode_rule(label, result),
))]
pub fn pool_target_mode_from_label(label: &str) -> Option<WarmPoolMode> {
    if label == "lane_default" {
        Some(WarmPoolMode::LaneDefault)
    } else if label == "operator_custom" {
        Some(WarmPoolMode::OperatorCustom)
    } else if label == "on_demand_cold" {
        Some(WarmPoolMode::OnDemandCold)
    } else {
        None
    }
}

/// Rule — Admit only the five existing stored target statuses.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures stored_target_status_rule(label, result),
))]
pub fn pool_target_status_from_label(label: &str) -> Option<WarmPoolStatus> {
    if label == "preparing" {
        Some(WarmPoolStatus::Preparing)
    } else if label == "active" {
        Some(WarmPoolStatus::Active)
    } else if label == "draining" {
        Some(WarmPoolStatus::Draining)
    } else if label == "removing" {
        Some(WarmPoolStatus::Removing)
    } else if label == "retired" {
        Some(WarmPoolStatus::Retired)
    } else {
        None
    }
}

/// Rule — Only a missing historical target revision is read as one.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures stored_target_revision_rule(stored, result),
))]
pub fn pool_target_read_revision(stored: Option<u64>) -> u64 {
    stored.unwrap_or(1)
}

/// Rule — A new target writes at least revision one within the signed BSON range.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures written_target_revision_rule(revision, result),
))]
pub fn pool_target_write_revision(revision: u64) -> Option<i64> {
    signed_value(if revision == 0 { 1 } else { revision })
}

/// Rule — The durable fence is the greatest stored or held fence, with zero for absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures target_durable_fence_rule(stored, held, result),
))]
pub fn pool_target_durable_fence(stored: Option<u64>, held: Option<u64>) -> u64 {
    let stored = stored.unwrap_or(0);
    match held {
        Some(fence) if fence > stored => fence,
        _ => stored,
    }
}
