//! Authority selection for replacement of an API-approved Sandbox key.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("owner_renewal_rules_spec.rs");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ApprovalBearerRoute {
    Ordinary,
    Refused,
    Live,
    Boundary,
    Expired,
}

/// The recorded expiry second can coincide with MongoDB's removal of custody.
#[cfg_attr(verus_keep_ghost, verus_spec(route =>
    ensures approval_expiry_result(authority_id, expiry, now, policy_revision, expected_policy, has_grant, has_replay_principal, route)
))]
pub fn approval_bearer_route(
    authority_id: Option<&[u8]>,
    expiry: Option<u64>,
    now: u64,
    policy_revision: u64,
    expected_policy: u64,
    has_grant: bool,
    has_replay_principal: bool,
) -> ApprovalBearerRoute {
    let Some(authority_id) = authority_id else {
        return ApprovalBearerRoute::Ordinary;
    };
    let personal_prefix = [b'p', b'e', b'r', b's', b'o', b'n', b'a', b'l', b':'];
    if authority_id.len() > personal_prefix.len() && authority_id.starts_with(&personal_prefix) {
        return ApprovalBearerRoute::Ordinary;
    }
    let api_prefix = [b'o', b'w', b'n', b'e', b'r', b'-', b'a', b'p', b'i', b':'];
    if !authority_id.starts_with(&api_prefix) {
        return ApprovalBearerRoute::Refused;
    }
    let Some(expiry) = expiry else {
        return ApprovalBearerRoute::Refused;
    };
    if expiry == 0 || policy_revision != expected_policy || has_grant || has_replay_principal {
        return ApprovalBearerRoute::Refused;
    }
    if now > expiry {
        ApprovalBearerRoute::Expired
    } else if now < expiry {
        ApprovalBearerRoute::Live
    } else {
        ApprovalBearerRoute::Boundary
    }
}

/// Current owner and live provider grant must cover the original approval.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures renewal_allowed(
    approved_ms, present, last_disabled_ms, recorded_id, current_grant, allowed
)))]
pub fn may_renew_approved_scope(
    approved_ms: i64,
    present: bool,
    last_disabled_ms: Option<i64>,
    recorded_id: Option<Option<u128>>,
    current_grant: Option<(u128, u64)>,
) -> bool {
    if !present || approved_ms <= 0 {
        return false;
    }
    if let Some(cutoff) = last_disabled_ms {
        if cutoff >= approved_ms {
            return false;
        }
    }
    match current_grant {
        Some((id, granted_at)) => match recorded_id {
            Some(Some(recorded_id)) => id == recorded_id,
            Some(None) => false,
            None => granted_at <= approved_ms as u64,
        },
        None => false,
    }
}

/// Every service named in the prepared request must be covered by the live grant.
#[cfg_attr(verus_keep_ghost, verus_spec(covers =>
    ensures renewal_scope_coverage(all_services, required@, allowed@, covers)
))]
pub fn renewal_scope_covers(all_services: bool, required: &[String], allowed: &[String]) -> bool {
    if all_services {
        return true;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            !all_services,
            i <= required@.len(),
            covered_prefix(required@, allowed@, i as int),
        decreases required@.len() - i,
    ))]
    while i < required.len() {
        let id = &required[i];
        let found = allowed.iter().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(equal: bool =>
                ensures equal == (candidate@ == id@)
            ))]
            |candidate| candidate.as_str() == id.as_str(),
        );
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(id@ == required@[i as int]@);
        }
        if !found {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(!service_is_covered(required@[i as int], allowed@));
                assert(!covered_prefix(required@, allowed@, required@.len() as int));
                assert(renewal_scope_coverage(all_services, required@, allowed@, false));
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(service_is_covered(required@[i as int], allowed@));
            assert(covered_prefix(required@, allowed@, i as int + 1));
        }
        i += 1;
    }
    true
}

/// Holds apply to one key generation and the service scope that requested it.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures renewal_scope_match_result(held, current, matches)
))]
pub fn renewal_scope_matches(held: (i64, i64), current: (i64, i64)) -> bool {
    held.0 == current.0 && held.1 == current.1
}

/// An owner wake invalidates the hold written by any earlier claim.
#[cfg_attr(verus_keep_ghost, verus_spec(current =>
    ensures renewal_wake_result(claim_revision, owner_revision, current)
))]
pub fn renewal_wake_is_current(claim_revision: i64, owner_revision: i64) -> bool {
    claim_revision == owner_revision
}

/// Give an owner seven days to act, or notify immediately for a blocked scope change.
#[cfg_attr(verus_keep_ghost, verus_spec(due =>
    ensures renewal_notice_result(approval_required, scope_needs_key, current_expiry, now_seconds, due)
))]
pub fn renewal_notice_due(
    approval_required: bool,
    scope_needs_key: bool,
    current_expiry: Option<u64>,
    now_seconds: u64,
) -> bool {
    if !approval_required {
        return false;
    }
    let notice_window_seconds = 7 * 24 * 60 * 60;
    scope_needs_key
        || match current_expiry {
            Some(expiry) => expiry <= now_seconds || expiry - now_seconds <= notice_window_seconds,
            None => false,
        }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RenewalHold {
    pub failures: i64,
    pub retry_at_ms: i64,
    pub notice: bool,
    pub append_notice: bool,
}

/// Persist a bounded growing delay and emit a notice only on its first transition.
#[cfg_attr(verus_keep_ghost, verus_spec(hold =>
    ensures renewal_hold_result(previous, announce, now_ms, hold)
))]
pub fn next_renewal_hold(
    previous: Option<(i64, bool)>,
    announce: bool,
    now_ms: i64,
) -> RenewalHold {
    let (failures, notified) = match previous {
        Some((i64::MAX, notified)) => (i64::MAX, notified),
        Some((failures, notified)) => (failures + 1, notified),
        None => (1, false),
    };
    let delay = match failures {
        ..=1 => 60_000,
        2 => 120_000,
        3 => 300_000,
        _ => 900_000,
    };
    RenewalHold {
        failures,
        retry_at_ms: if now_ms > i64::MAX - delay {
            i64::MAX
        } else {
            now_ms + delay
        },
        notice: notified || announce,
        append_notice: announce && !notified,
    }
}
