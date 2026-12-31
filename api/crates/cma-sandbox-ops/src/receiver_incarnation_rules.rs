//! Decisions over verified receiver observations and their original lease.

use crate::unpublished_recovery_rules::receiver_lease_live;
use cma_operation_runner::receiver::{receiver_claim_context_matches, ReceiverClaim};
use cma_sandbox_domain::lease::ActiveOpLease;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_incarnation_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReceiverClockSource<T> {
    Reuse(T),
    Sample,
}

// Rule — Reuse the existing clock pair when present. Sample the clock only when no pair exists.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures receiver_clock_source_rule(cached, source)))]
pub fn receiver_clock_source<T>(cached: Option<T>) -> ReceiverClockSource<T> {
    match cached {
        Some(sample) => ReceiverClockSource::Reuse(sample),
        None => ReceiverClockSource::Sample,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatermarkPlan<T> {
    Skip,
    Observed(T),
    Read,
}

// Rule — A bound reservation needs no watermark. Otherwise use the exact authenticated observation before requesting a separate provider read.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures receiver_watermark_plan_rule(bound, observed, plan)))]
pub fn receiver_watermark_plan<T>(bound: bool, observed: Option<T>) -> WatermarkPlan<T> {
    if bound {
        WatermarkPlan::Skip
    } else {
        match observed {
            Some(watermark) => WatermarkPlan::Observed(watermark),
            None => WatermarkPlan::Read,
        }
    }
}

// Rule — Binding accepts only the installed epoch, the complete original claim frame and an unchanged or extended original lease.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures bound_receiver_current_rule(observed, original, installed_epoch, current)))]
pub fn bound_receiver_current(
    observed: ReceiverClaim<'_>,
    original: ReceiverClaim<'_>,
    installed_epoch: u64,
) -> bool {
    observed.epoch == installed_epoch
        && receiver_claim_context_matches(observed, original)
        && observed.lease.renews(original.lease)
}

// Rule — A live fallback must retain every original lease identity field and remain strictly before the observed expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(lease => ensures renewed_revive_lease_rule(original, observed, now, lease)))]
pub fn renewed_revive_lease(
    original: &ActiveOpLease,
    observed: Option<ActiveOpLease>,
    now: i64,
) -> Option<ActiveOpLease> {
    match observed {
        Some(lease)
            if lease.renews(original) && receiver_lease_live(now, lease.observe().until_ms) =>
        {
            Some(lease)
        }
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatermarkFailure {
    Unavailable,
    Unsupported,
    Revoked,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatermarkDisposition {
    Continue,
    Conflict,
    Corrupt,
}

// Rule — Only unavailable or unsupported watermark observations continue without evidence. Revoked is conflict, and other failures remain corrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_watermark_failure_rule(failure, result)))]
pub fn receiver_watermark_failure(failure: WatermarkFailure) -> WatermarkDisposition {
    match failure {
        WatermarkFailure::Unavailable | WatermarkFailure::Unsupported => {
            WatermarkDisposition::Continue
        }
        WatermarkFailure::Revoked => WatermarkDisposition::Conflict,
        WatermarkFailure::Other => WatermarkDisposition::Corrupt,
    }
}
