//! Validation of the original service grant and revision held by a Sandbox.

use std::cmp::Ordering;

use cma_types::content_digest::order::compare;
use cma_types::{contains_control, seconds_from_rfc3339, trimmed};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_service_validation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ServiceGrant<'a> {
    pub owner: &'a str,
    pub author: &'a str,
    pub authorized_at: &'a str,
    pub previous_at: u64,
    pub updated_at: u64,
    pub count: usize,
    pub floor: u64,
    pub previous_floor: u64,
    pub reserved: u64,
}

// Rule — Check original grant author, time bounds, nonempty roster and strictly increasing generation.
#[cfg_attr(verus_keep_ghost, verus_spec(stamp => ensures sandbox_service_grant_result(&grant, stamp)))]
pub fn sandbox_service_grant(grant: ServiceGrant<'_>) -> Result<u64, ()> {
    let Some(at) = seconds_from_rfc3339(grant.authorized_at) else {
        return Err(());
    };
    if grant.author != grant.owner
        || at < grant.previous_at
        || at > grant.updated_at
        || grant.count == 0
        || grant.floor <= grant.previous_floor
        || grant.floor > grant.reserved
    {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(utc_text_result(grant.authorized_at, Some(at)));
            assert(!service_grant_authorized(&grant, at));
            assert(exists |second: u64| #[trigger] utc_text_result(grant.authorized_at, Some(second))
                && !service_grant_authorized(&grant, second));
        }
        Err(())
    } else {
        Ok(at)
    }
}

// Rule — An additional service identifier is bounded, trimmed and free of controls.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures sandbox_additional_service_result(value, valid)))]
pub fn sandbox_additional_service(value: &str) -> bool {
    !value.as_bytes().is_empty()
        && value.as_bytes().len() <= 256
        && trimmed(value)
        && !contains_control(value)
}

// Rule — A historical runtime service keeps its original spelling and the historical byte bound.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures sandbox_runtime_service_result(value, valid)))]
pub fn sandbox_runtime_service(value: &str) -> bool {
    !value.as_bytes().is_empty() && value.as_bytes().len() <= 512 && !contains_control(value)
}

// Rule — Compare adjacent stored service names in their strict UTF-8 order.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures sandbox_service_pair_result(left, right, valid)))]
pub fn sandbox_service_pair(left: &str, right: &str) -> bool {
    match compare(left.as_bytes(), right.as_bytes()) {
        Ordering::Less => true,
        Ordering::Equal => false,
        Ordering::Greater => {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                cma_types::content_digest::order::lex_order_excludes_reverse(right.spec_bytes(), left.spec_bytes());
            }
            false
        }
    }
}

// Rule — A maximum of 32 distinct additional services may be retained across all grants.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_service_count_result(prior, additional, result)))]
pub fn sandbox_service_count(prior: usize, additional: usize) -> Option<usize> {
    let Some(total) = prior.checked_add(additional) else {
        return None;
    };
    if total <= 32 {
        Some(total)
    } else {
        None
    }
}

// Rule — Scope revisions require managed custody, a positive revision and the original Sandbox owner.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures sandbox_service_scope_identity_result(managed, revision, owner, author, valid)))]
pub fn sandbox_service_scope_identity(
    managed: bool,
    revision: u64,
    owner: &str,
    author: &str,
) -> bool {
    managed && revision > 0 && owner == author
}

// Rule — Scope authorization lies after original binding and within the Sandbox record's time window.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures sandbox_service_scope_stamps_result(bound, authorized, created, updated, valid)))]
pub fn sandbox_service_scope_stamps(
    bound: &str,
    authorized: &str,
    created: &str,
    updated: &str,
) -> bool {
    let Some(bound) = seconds_from_rfc3339(bound) else {
        return false;
    };
    let Some(authorized) = seconds_from_rfc3339(authorized) else {
        return false;
    };
    if bound > authorized {
        return false;
    }
    let Some(created) = seconds_from_rfc3339(created) else {
        return false;
    };
    let Some(updated) = seconds_from_rfc3339(updated) else {
        return false;
    };
    created <= authorized && authorized <= updated
}

// Rule — Scope custody starts after the last grant and never beyond the original reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures sandbox_service_scope_floor_result(floor, reserved, prior, valid)))]
pub fn sandbox_service_scope_floor(floor: u64, reserved: u64, prior: Option<u64>) -> bool {
    floor > 0
        && floor <= reserved
        && match prior {
            Some(prior) => prior < floor,
            None => true,
        }
}
