//! Public outcome of signed session reconciliation.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("access_receipt_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccessReply {
    NoContent,
    SessionRequired,
}

// Rule — Only a receipt from successful reconciliation permits an empty confirmation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures access_reply_rule(ready, result)
))]
pub fn access_reply(ready: bool) -> AccessReply {
    if ready {
        AccessReply::NoContent
    } else {
        AccessReply::SessionRequired
    }
}
