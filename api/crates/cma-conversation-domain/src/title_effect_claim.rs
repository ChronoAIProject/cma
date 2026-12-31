//! Match the retained title intent to the claim that may run the effect.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("title_effect_claim_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TitleClaimIdentity<'a, Time> {
    pub agent: &'a str,
    pub holder: &'a str,
    pub token: &'a str,
    pub acquired_ms: Time,
    pub expires_ms: Time,
}

// Rule — Only the same Agent, holder, token and converted claim times can run the original generation effect.
#[cfg_attr(verus_keep_ghost, verus_spec(matched =>
    ensures title_effect_claim_rule(intent, claim, generate, matched),
))]
pub fn title_effect_matches_claim(
    intent: TitleClaimIdentity<'_, u64>,
    claim: TitleClaimIdentity<'_, Option<u64>>,
    generate: bool,
) -> bool {
    intent.agent == claim.agent
        && intent.holder == claim.holder
        && intent.token == claim.token
        && claim.acquired_ms == Some(intent.acquired_ms)
        && claim.expires_ms == Some(intent.expires_ms)
        && generate
}

// Rule — Retry after one interval for attempts 0 and 1, two for attempt 2, and four thereafter.
#[cfg_attr(verus_keep_ghost, verus_spec(multiplier =>
    ensures title_retry_rule(attempts, multiplier),
))]
pub fn title_retry_multiplier(attempts: u32) -> u64 {
    match attempts {
        0 | 1 => 1,
        2 => 2,
        _ => 4,
    }
}
