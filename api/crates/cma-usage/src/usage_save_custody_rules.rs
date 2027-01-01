//! Select the Sandbox save custody effects and choose the first ledger step.
use crate::{sandbox_usage::SandboxUsage, usage_store_rules::usage_needs_rebaseline};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("usage_save_custody_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum UsageSaveWrite<'a, T> {
    Acquisition(&'a T),
    Replacement,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct UsageSaveCustody<'a, T> {
    pub retain_authority_floor: bool,
    pub write: UsageSaveWrite<'a, T>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures
    usage_save_custody_rule(acquisition, protocol_present, &plan)
))]
pub fn usage_save_custody<T>(
    acquisition: Option<&T>,
    protocol_present: bool,
) -> UsageSaveCustody<'_, T> {
    let write = match acquisition {
        Some(filter) => UsageSaveWrite::Acquisition(filter),
        None => UsageSaveWrite::Replacement,
    };
    UsageSaveCustody {
        retain_authority_floor: acquisition.is_some() && protocol_present,
        write,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures
    usage_save_image_fence_rule(previous_origin, next_origin, previous_image, next_image, fence)
))]
pub fn usage_save_image_fence(
    previous_origin: Option<u8>,
    next_origin: Option<u8>,
    previous_image: Option<&str>,
    next_image: Option<&str>,
) -> bool {
    let same_image = match (previous_image, next_image) {
        (Some(previous), Some(next)) => previous == next,
        (None, None) => true,
        _ => false,
    };
    previous_origin != next_origin || !same_image
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum UsageSourceDispatch<'a> {
    Rebaseline(&'a SandboxUsage),
    ReadMode(Option<&'a SandboxUsage>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(dispatch => ensures
    usage_source_dispatch_rule(previous, expected, dispatch)
))]
pub fn usage_source_dispatch(
    previous: Option<&SandboxUsage>,
    expected: (u64, u64),
) -> UsageSourceDispatch<'_> {
    if let Some(retained) = previous {
        let source = Some((retained.source_seq, retained.source_revision));
        if usage_needs_rebaseline(source, expected) {
            return UsageSourceDispatch::Rebaseline(retained);
        }
    }
    UsageSourceDispatch::ReadMode(previous)
}
