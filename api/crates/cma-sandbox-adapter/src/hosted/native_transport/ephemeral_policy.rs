#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ephemeral_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeReplyRead {
    Discard,
    DesktopRefusal,
    Body(usize),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures native_reply_read_rule(status, mutation, limit, refusal_limit, plan)))]
pub fn native_reply_read(
    status: u16,
    mutation: bool,
    limit: usize,
    refusal_limit: usize,
) -> NativeReplyRead {
    if 200 <= status && status <= 299 {
        NativeReplyRead::Body(limit)
    } else if mutation {
        NativeReplyRead::Body(if limit < refusal_limit {
            limit
        } else {
            refusal_limit
        })
    } else if status == 503 {
        NativeReplyRead::DesktopRefusal
    } else {
        NativeReplyRead::Discard
    }
}
