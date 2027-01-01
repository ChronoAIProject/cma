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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LifecyclePublicOwnedSandbox<'a> {
    pub id: &'a str,
    pub lifecycle_operation: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecyclePublicOwnedAllocation<'a> {
    Absent,
    Found(&'a str),
    Duplicate,
}

// Rule — Keep the exact single Sandbox of this lifecycle operation from all visited rows. A second match always conflicts.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_public_owned_allocation_rule(operation, previous, page, result)))]
pub fn lifecycle_public_owned_allocation<'a>(
    operation: &str,
    previous: Option<&'a str>,
    page: &[LifecyclePublicOwnedSandbox<'a>],
) -> LifecyclePublicOwnedAllocation<'a> {
    let mut found = previous;
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        i <= page.len(),
        unique_public_allocation(operation, previous, page@, i as int, found),
        decreases page.len() - i,
    ))]
    while i < page.len() {
        let row = page[i];
        let matches = match row.lifecycle_operation {
            Some(admitted) => admitted == operation,
            None => false,
        };
        if matches {
            if found.is_some() {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    let current = i as int;
                    assert(public_owner_match(operation, page@[current]));
                    if previous.is_none() {
                        let earlier = choose|j: int| 0 <= j < current
                            && public_owner_match(operation, #[trigger] page@[j]);
                        assert(0 <= earlier < current < page@.len());
                        assert(public_owner_match(operation, page@[earlier]));
                        assert(public_owner_match(operation, page@[current]));
                    }
                }
                return LifecyclePublicOwnedAllocation::Duplicate;
            }
            found = Some(row.id);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(public_owner_match(operation, page@[i as int]) == matches);
        }
        i += 1;
    }
    match found {
        Some(id) => LifecyclePublicOwnedAllocation::Found(id),
        None => LifecyclePublicOwnedAllocation::Absent,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecyclePublicRetryRoute {
    MissingTask,
    UseExisting,
    RecoverOwned,
}

// Rule — A recorded task message is necessary. Prefer its existing Sandbox before trying to recover an owned allocation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_public_retry_route_rule(message, sandbox, result)))]
pub fn lifecycle_public_retry_route(
    message: Option<&str>,
    sandbox: Option<&str>,
) -> LifecyclePublicRetryRoute {
    match (message, sandbox) {
        (None, _) => LifecyclePublicRetryRoute::MissingTask,
        (Some(_), Some(_)) => LifecyclePublicRetryRoute::UseExisting,
        (Some(_), None) => LifecyclePublicRetryRoute::RecoverOwned,
    }
}

// Rule — Apply the original validated URL and commit only to an existing repository.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_public_pin_application_rule(pin, archive_available, repository_present, result)))]
pub fn lifecycle_public_pin_application<'a>(
    pin: LifecyclePublicPin<'a>,
    archive_available: bool,
    repository_present: bool,
) -> Option<LifecyclePublicPin<'a>> {
    if archive_available && repository_present {
        Some(pin)
    } else {
        None
    }
}
