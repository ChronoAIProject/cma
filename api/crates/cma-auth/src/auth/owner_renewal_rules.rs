//! Authority selection for replacement of an API-approved Sandbox key.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("owner_renewal_rules_spec.rs");

/// The retained approval is durable. The API token that admitted it is not.
/// Use whole seconds and wait until the second containing expiry has passed.
#[cfg_attr(verus_keep_ghost, verus_spec(expired =>
    ensures approval_expiry_result(recorded_expiry_seconds, now_seconds, expired)
))]
pub fn approval_bearer_expired(recorded_expiry_seconds: u64, now_seconds: u64) -> bool {
    recorded_expiry_seconds < now_seconds
}

/// Require a current account and provider grant, both covering the original
/// approval. A newly issued grant must not silently replace a withdrawn one.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures renewal_allowed(
    approved_ms, present, last_disabled_ms, covering_consent_since_ms, allowed
)))]
pub fn may_renew_approved_scope(
    approved_ms: i64,
    present: bool,
    last_disabled_ms: Option<i64>,
    covering_consent_since_ms: Option<u64>,
) -> bool {
    if !present || approved_ms <= 0 {
        return false;
    }
    if let Some(cutoff) = last_disabled_ms {
        if cutoff >= approved_ms {
            return false;
        }
    }
    match covering_consent_since_ms {
        Some(granted_at) => granted_at <= approved_ms as u64,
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
