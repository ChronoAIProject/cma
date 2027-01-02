//! Validate the actual service rosters of a retained Sandbox.

use crate::sandbox_service_validation::sandbox_service_pair;
use cma_types::ServiceId;

pub mod grants;
pub mod scope;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_service_rosters_spec.rs");

/// Rule — Every adjacent stored service must be strictly ordered by its original text.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures service_roster_order_result(services, valid)))]
pub fn service_roster_ordered(services: &[ServiceId]) -> bool {
    if services.is_empty() {
        return true;
    }
    let mut at = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        1 <= at <= services.len(),
        service_order_prefix(services, at as int),
        decreases services.len() - at,
    ))]
    while at < services.len() {
        if !sandbox_service_pair(services[at - 1].as_str(), services[at].as_str()) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!service_order_prefix(services, services.len() as int));
            }
            return false;
        }
        at += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        service_order_no_repeats(services);
    }
    true
}

/// Rule — Membership compares the exact identifier text without normalization.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures service_roster_membership_result(services, service, found)))]
pub fn service_roster_contains(services: &[ServiceId], service: &str) -> bool {
    let mut at = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        at <= services.len(),
        forall |i: int| 0 <= i < at ==> (#[trigger] services@[i]).0@ != service@,
        decreases services.len() - at,
    ))]
    while at < services.len() {
        if services[at].as_str() == service {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(service_member(services, service@));
            }
            return true;
        }
        at += 1;
    }
    false
}
