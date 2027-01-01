//! Qualify fresh public repository allocation and verify the exact retained pin.

use crate::lifecycle_readiness_rules::lifecycle_public_allocation;
use crate::outbox_debt_write_rules::debt_lease_text;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_public_repository_rules_spec.rs");

// Rule — Both feature settings must be enabled and the actual runtime image must appear in the qualified roster.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_public_image_allocation_rule(writer, managed, image, qualified, result)))]
pub fn lifecycle_public_image_allocation(
    writer: Option<bool>,
    managed: Option<bool>,
    image: Option<&str>,
    qualified: Option<&[&str]>,
) -> bool {
    let (Some(image_text), Some(roster)) = (image, qualified) else {
        return false;
    };
    lifecycle_public_allocation(
        writer == Some(true),
        managed == Some(true),
        debt_lease_text(roster, image_text),
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LifecyclePublicPin<'a> {
    pub url: &'a str,
    pub commit: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecyclePublicResolution<'a> {
    TimedOut,
    Unavailable,
    Resolved(LifecyclePublicPin<'a>),
}

// Rule — Only a successful resolution with the original URL and original commit permits fresh allocation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_public_pin_matches_rule(expected, observed, result)))]
pub fn lifecycle_public_pin_matches(
    expected: LifecyclePublicPin<'_>,
    observed: LifecyclePublicResolution<'_>,
) -> bool {
    match observed {
        LifecyclePublicResolution::Resolved(pin) => {
            pin.url == expected.url && pin.commit == expected.commit
        }
        LifecyclePublicResolution::TimedOut | LifecyclePublicResolution::Unavailable => false,
    }
}
