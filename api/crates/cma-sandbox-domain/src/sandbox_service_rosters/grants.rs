//! Validate legacy service grants against the initial reaches and retained predecessors.

use super::{service_roster_contains, service_roster_ordered};
use crate::{
    SandboxModelError,
    sandbox_service_validation::{
        ServiceGrant, sandbox_additional_service, sandbox_service_count, sandbox_service_grant,
    },
};
use cma_types::{ServiceId, seconds_from_rfc3339};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("grants_spec.rs");

/// The original author, time, names and generation floor of one grant.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StoredServiceGrant<'a> {
    pub author: &'a str,
    pub authorized_at: &'a str,
    pub services: &'a [ServiceId],
    pub floor: u64,
}

/// Original Sandbox authority and immutable creation scope.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LegacyServiceParent<'a> {
    pub owner: &'a str,
    pub created: &'a str,
    pub updated: &'a str,
    pub reserved: u64,
    pub reaches: &'a [ServiceId],
}

/// Rule — A service added by this grant must not occur in any earlier grant.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures earlier_grant_membership_result(prior, service, found)))]
pub fn earlier_grant_contains(prior: &[StoredServiceGrant<'_>], service: &str) -> bool {
    let mut at = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        at <= prior.len(),
        forall |i: int| 0 <= i < at ==> !service_member((#[trigger] prior@[i]).services, service@),
        decreases prior.len() - at,
    ))]
    while at < prior.len() {
        if service_roster_contains(prior[at].services, service) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(earlier_grant_member(prior, service@));
            }
            return true;
        }
        at += 1;
    }
    false
}

/// Rule — First check the exact stored order of this grant. Each actual
/// additional name must be valid and new to the immutable and prior rosters.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures legacy_grant_roster_result(reaches, prior, services, valid)))]
pub fn legacy_grant_roster_valid(
    reaches: &[ServiceId],
    prior: &[StoredServiceGrant<'_>],
    services: &[ServiceId],
) -> bool {
    if !service_roster_ordered(services) {
        return false;
    }
    let mut at = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        at <= services.len(),
        service_order_prefix(services, services@.len() as int),
        service_roster_distinct(services),
        new_grant_prefix(reaches, prior, services, at as int),
        decreases services.len() - at,
    ))]
    while at < services.len() {
        let service = services[at].as_str();
        if !sandbox_additional_service(service)
            || service_roster_contains(reaches, service)
            || earlier_grant_contains(prior, service)
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!new_grant_service(reaches, prior, service@));
                assert(!new_grant_prefix(reaches, prior, services, services@.len() as int));
            }
            return false;
        }
        at += 1;
    }
    true
}

/// Rule — With no grants, leave legacy timestamps untouched. Otherwise read
/// original creation and update times and validate each grant in stored order.
/// The total counts only added services, at most 32 across the entire history.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_service_grants_result(parent, grants, result)))]
pub fn validate_legacy_service_grants(
    parent: LegacyServiceParent<'_>,
    grants: &[StoredServiceGrant<'_>],
) -> Result<(), SandboxModelError> {
    let invalid = SandboxModelError::InvalidValue {
        field: "sandbox.service_access",
    };
    if grants.is_empty() {
        return Ok(());
    }
    let Some(created) = seconds_from_rfc3339(parent.created) else {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { grant_stamp_observed(parent.created, None); }
        return Err(invalid);
    };
    let Some(updated) = seconds_from_rfc3339(parent.updated) else {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { grant_stamp_observed(parent.updated, None); }
        return Err(invalid);
    };

    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        grant_stamp_observed(parent.created, Some(created));
        grant_stamp_observed(parent.updated, Some(updated));
    }
    let mut at = 0;
    let mut previous_at = created;
    let mut previous_floor = 0;
    let mut count = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        at <= grants.len(),
        invalid == SandboxModelError::InvalidValue { field: "sandbox.service_access" },
        grant_stamp_valid(parent.created),
        grant_stamp_valid(parent.updated),
        created == grant_stamp_seconds(parent.created),
        updated == grant_stamp_seconds(parent.updated),
        grant_history_prefix(parent, grants, created, updated, at as int),
        previous_at == grant_previous_at(grants, created, at as int),
        previous_floor == grant_previous_floor(grants, at as int),
        count == grant_service_total(grants@, at as nat),
        decreases grants.len() - at,
    ))]
    while at < grants.len() {
        let grant = grants[at];
        let header = ServiceGrant {
            owner: parent.owner,
            author: grant.author,
            authorized_at: grant.authorized_at,
            previous_at,
            updated_at: updated,
            count: grant.services.len(),
            floor: grant.floor,
            previous_floor,
            reserved: parent.reserved,
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost saved_header = header; }
        let observed = sandbox_service_grant(header);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            grant_header_observed(&saved_header, observed);
            grant_count_next(grants@, at as nat);
            grant_history_row_components(parent, grants, created, updated, at as int, &saved_header);
        }
        let Ok(authorized) = observed else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!grant_history_row(parent, grants, created, updated, at as int));
                assert(!grant_history_prefix(parent, grants, created, updated, grants@.len() as int));
                assert(!legacy_grant_history_accepted(parent, grants));
                assert(legacy_service_grants_result(parent, grants, Err(invalid)));
            }
            return Err(invalid);
        };
        if !legacy_grant_roster_valid(parent.reaches, &grants[..at], grant.services) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!grant_history_row(parent, grants, created, updated, at as int));
                assert(!grant_history_prefix(parent, grants, created, updated, grants@.len() as int));
                assert(!legacy_grant_history_accepted(parent, grants));
                assert(legacy_service_grants_result(parent, grants, Err(invalid)));
            }
            return Err(invalid);
        }
        let Some(total) = sandbox_service_count(count, grant.services.len()) else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!grant_history_row(parent, grants, created, updated, at as int));
                assert(!grant_history_prefix(parent, grants, created, updated, grants@.len() as int));
                assert(!legacy_grant_history_accepted(parent, grants));
                assert(legacy_service_grants_result(parent, grants, Err(invalid)));
            }
            return Err(invalid);
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(authorized == grant_stamp_seconds(grant.authorized_at));
            assert(grant_history_row(parent, grants, created, updated, at as int));
            assert(grant_previous_at(grants, created, at as int + 1) == authorized);
            assert(grant_service_total(grants@, at as nat + 1) == total);
            assert(grant_history_prefix(parent, grants, created, updated, at as int + 1));
        }
        previous_at = authorized;
        previous_floor = grant.floor;
        count = total;
        at += 1;
    }
    Ok(())
}
