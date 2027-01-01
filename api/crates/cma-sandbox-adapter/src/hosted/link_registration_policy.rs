//! Bind a completed attachment only to the original observed link and epochs.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("link_registration_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures link_unseen_orders_rule(current, observed, matches)))]
pub fn link_unseen_orders_match(current: [(u64, u64); 2], observed: [(u64, u64); 2]) -> bool {
    current[0].0 == observed[0].0
        && current[0].1 == observed[0].1
        && current[1].0 == observed[1].0
        && current[1].1 == observed[1].1
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures link_retained_receipt_rule(same_stream, held_fence, proof_fence, allowed)))]
pub fn link_retained_receipt_allowed(same_stream: bool, held_fence: u64, proof_fence: u64) -> bool {
    same_stream && proof_fence >= held_fence
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RegistrationRoute<Proof, Domain> {
    Refuse,
    Verify(Proof),
    Existing(Domain),
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures link_registration_route_rule(current, observed, proof, domain, route)))]
pub fn link_registration_route<Proof, Domain>(
    current: (u64, u64),
    observed: (u64, u64),
    proof: Option<Proof>,
    domain: Domain,
) -> RegistrationRoute<Proof, Domain> {
    if current.0 != observed.0 || current.1 != observed.1 {
        RegistrationRoute::Refuse
    } else {
        match proof {
            Some(proof) => RegistrationRoute::Verify(proof),
            None => RegistrationRoute::Existing(domain),
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures next_link_id_rule(prior, next)))]
pub fn next_link_id(prior: u64) -> u64 {
    if prior == u64::MAX {
        1
    } else {
        prior + 1
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures link_registration_cleanup_rule(registered, finished, matches)))]
pub fn link_registration_cleanup_matches(registered: Option<u64>, finished: u64) -> bool {
    registered == Some(finished)
}
