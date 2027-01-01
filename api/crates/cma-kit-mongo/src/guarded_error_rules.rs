#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("guarded_error_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum GuardedErrorPayload<I, M> {
    Invalid(I),
    Mongo(M),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct GuardedErrorView<I, M> {
    pub displayed: GuardedErrorPayload<I, M>,
    pub source: Option<M>,
}

/// Rule — Display the original payload and retain a source only for the original Mongo error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guarded_error_view_rule(payload, result)))]
pub fn guarded_error_view<I, M: Copy>(
    payload: GuardedErrorPayload<I, M>,
) -> GuardedErrorView<I, M> {
    let source = match &payload {
        GuardedErrorPayload::Invalid(_) => None,
        GuardedErrorPayload::Mongo(error) => Some(*error),
    };
    GuardedErrorView {
        displayed: payload,
        source,
    }
}
