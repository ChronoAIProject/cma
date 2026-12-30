#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("effect_outcome_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum EffectReply {
    Succeeded,
    DriverError {
        server_refusal: bool,
        unknown_commit: bool,
        retryable_write: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures effect_outcome_rule(&reply, result)))]
pub fn effect_outcome(reply: EffectReply) -> Option<&'static str> {
    match reply {
        EffectReply::Succeeded => Some("acknowledged"),
        EffectReply::DriverError {
            server_refusal: true,
            unknown_commit: false,
            retryable_write: false,
        } => Some("server_refused"),
        EffectReply::DriverError { .. } => None,
    }
}
