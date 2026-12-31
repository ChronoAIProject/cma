//! Plain-data checks for a decoded retained title intent.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("title_effect_intent_spec.rs");

// Rule — The intent names a nonempty Agent ID that fits 256 UTF-8 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures title_effect_agent_rule(agent, valid),
))]
#[allow(clippy::needless_as_bytes)]
pub fn valid_title_effect_agent(agent: &str) -> bool {
    (1..=256).contains(&agent.as_bytes().len())
}

// Rule — A claim holder has a visible character and fits 256 UTF-8 bytes.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures title_holder_rule(holder, valid)))]
pub fn valid_title_holder(holder: &str) -> bool {
    holder.as_bytes().len() <= 256
        && holder.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(nonblank: bool =>
                ensures nonblank == !character.is_whitespace(),
            ))]
            |character: char| !character.is_whitespace(),
        )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TitleEffectFields<'a> {
    pub holder: &'a str,
    pub claim_token: &'a str,
    pub strategy: &'a str,
    pub turn_sequence: u64,
    pub acquired_ms: u64,
    pub expires_ms: u64,
    /// Whether the transcript and request digests are both canonical SHA-256 text.
    pub digests_valid: bool,
}

// Rule — Require bounded claim fields, a positive signed turn, the exact lease interval and both original lowercase digests.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures title_effect_fields_rule(fields, claim_ms, valid),
))]
#[allow(clippy::needless_as_bytes)]
pub fn valid_title_effect_fields(fields: TitleEffectFields<'_>, claim_ms: u64) -> bool {
    valid_title_holder(fields.holder)
        && (1..=256).contains(&fields.claim_token.as_bytes().len())
        && (1..=128).contains(&fields.strategy.as_bytes().len())
        && (1..=i64::MAX as u64).contains(&fields.turn_sequence)
        && fields.expires_ms <= i64::MAX as u64
        && fields.expires_ms.checked_sub(fields.acquired_ms) == Some(claim_ms)
        && fields.digests_valid
}
