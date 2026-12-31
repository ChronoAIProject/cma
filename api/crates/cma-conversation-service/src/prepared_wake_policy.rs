//! Admission and lane custody for retained PreparedBuffer receipts.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_wake_policy_spec.rs");

/// Maximum receipts this member can hold for its PreparedBuffer worker.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_HELD: usize = 1024;

// Rule — A member holds another receipt only while its retained count is below 1,024.
#[cfg_attr(verus_keep_ghost, verus_spec(available => ensures prepared_handoff_available_rule(held, available)))]
pub fn prepared_handoff_available(held: usize) -> bool {
    held < MAX_HELD
}

// Rule — A picking pass keeps a receipt only when the receipt's exact bucket is in the pass.
#[cfg_attr(verus_keep_ghost, verus_spec(retain => ensures prepared_bucket_owned_rule(owned, bucket, retain)))]
pub fn prepared_bucket_owned(owned: &[u16], bucket: u16) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= owned.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] owned@[i] != bucket,
        decreases owned.len() - index,
    ))]
    while index < owned.len() {
        if owned[index] == bucket {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum WakeRoute<P> {
    Local,
    Peer(P),
    NoOwner,
    NoCurrentView,
    Unrouted,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WakePlan<P> {
    Forward(P),
    Hold {
        notify: bool,
        log_missing_owner: bool,
    },
}

// Rule — Forward an exact named peer. For a local hold, wake only the local owner and preserve missing-owner diagnostics.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures prepared_wake_route_rule(&observed, &plan)))]
pub fn prepared_wake_route<P>(observed: WakeRoute<P>) -> WakePlan<P> {
    match observed {
        WakeRoute::Peer(peer) => WakePlan::Forward(peer),
        WakeRoute::Local => WakePlan::Hold {
            notify: true,
            log_missing_owner: false,
        },
        WakeRoute::NoOwner | WakeRoute::NoCurrentView => WakePlan::Hold {
            notify: false,
            log_missing_owner: true,
        },
        WakeRoute::Unrouted => WakePlan::Hold {
            notify: false,
            log_missing_owner: false,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparedReply {
    Accepted,
    Backpressure,
    Unsupported,
    Refused,
}

// RFC 9110 sections 15.3.5 and 15.5.5, and RFC 6585 section 4.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_NO_CONTENT: u16 = 204;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_NOT_FOUND: u16 = 404;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_TOO_MANY_REQUESTS: u16 = 429;

// Rule — Only HTTP 204 delivers the receipt. HTTP 404 and 429 have distinct retained outcomes.
#[cfg_attr(verus_keep_ghost, verus_spec(reply => ensures prepared_reply_rule(status, reply)))]
pub fn prepared_reply(status: u16) -> PreparedReply {
    match status {
        HTTP_NO_CONTENT => PreparedReply::Accepted,
        HTTP_NOT_FOUND => PreparedReply::Unsupported,
        HTTP_TOO_MANY_REQUESTS => PreparedReply::Backpressure,
        _ => PreparedReply::Refused,
    }
}
