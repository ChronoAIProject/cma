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

// Rule — Receipt fields allow at most 256 UTF-8 bytes without C0 or C1 control characters.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures prepared_receipt_field_rule(value, required, valid)))]
pub fn prepared_receipt_field(value: &str, required: bool) -> bool {
    (!required || !value.is_empty())
        && value.as_bytes().len() <= 256
        && !value.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(control: bool => ensures control == prepared_receipt_control(ch)))]
            |ch: char| ch <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&ch),
        )
}

// Rule — All six required receipt fields and the optional pod UID must satisfy their own text limits.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures prepared_receipt_fields_rule(required@, pod_uid, valid)))]
pub fn prepared_receipt_fields(required: &[&str; 6], pod_uid: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 <= index <= 6,
            forall |i: int| 0 <= i < index ==> prepared_receipt_field_rule(#[trigger] required@[i], true, true),
        decreases 6 - index,
    ))]
    while index < 6 {
        if !prepared_receipt_field(required[index], true) {
            return false;
        }
        index += 1;
    }
    prepared_receipt_field(pod_uid, false)
}

/// The original number of sends allowed in a prepared wake window.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_RELAY_ATTEMPTS: u32 = 8;

// Rule — A prepared receipt exhausts its send window at the eighth attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(full => ensures prepared_window_full_rule(attempts, full)))]
pub fn prepared_window_full(attempts: u32) -> bool {
    attempts >= MAX_RELAY_ATTEMPTS
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparedAttempt {
    Send { attempt: u32, reset_cooldown: bool },
    Wait,
}

// Rule — Use the next attempt in an open window, keep a cooling receipt unchanged, or restart at one.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures prepared_attempt_rule(attempts, cooling, action)))]
pub fn prepared_attempt(attempts: u32, cooling: bool) -> PreparedAttempt {
    if !prepared_window_full(attempts) {
        PreparedAttempt::Send { attempt: attempts + 1, reset_cooldown: false }
    } else if cooling {
        PreparedAttempt::Wait
    } else {
        PreparedAttempt::Send { attempt: 1, reset_cooldown: true }
    }
}
