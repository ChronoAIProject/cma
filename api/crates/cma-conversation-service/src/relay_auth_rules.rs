//! Decide relay admission from the observed headers, deadlines and nonce map.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("relay_auth_rules_spec.rs");

// Rule — Issue the original ten-second expiry when it fits the wire's second count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_proof_expiry_rule(now, result)))]
pub fn relay_proof_expiry(now: u64) -> Option<u64> {
    now.checked_add(10)
}

// Rule — The original proof expiry is exclusive on receipt and at most ten seconds ahead.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_proof_fresh_rule(observed, expires, result)))]
pub fn relay_proof_fresh<Error>(observed: Result<u64, Error>, expires: u64) -> bool {
    match observed {
        Ok(now) => expires > now && u128::from(expires) <= u128::from(now) + 10,
        Err(_) => false,
    }
}

// Rule — The nonce table retains only entries whose original expiry is still ahead.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_keep_nonce_rule(now, expires, result)))]
pub fn relay_keep_nonce(now: u64, expires: u64) -> bool {
    expires > now
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum NonceAdmission {
    Full,
    CheckRetained,
    Replay,
    Accept,
}

// Rule — A full table refuses before consulting its retained keys. A retained nonce cannot be reused.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_admit_nonce_rule(count, retained, result)))]
pub fn relay_admit_nonce(count: usize, retained: Option<bool>) -> NonceAdmission {
    if count >= 8192 {
        return NonceAdmission::Full;
    }
    match retained {
        None => NonceAdmission::CheckRetained,
        Some(true) => NonceAdmission::Replay,
        Some(false) => NonceAdmission::Accept,
    }
}

// Rule — A single reply receipt header is required before it can be decoded and checked.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_unique_receipt_rule(headers, result)))]
pub fn relay_unique_receipt(headers: usize) -> bool {
    headers == 1
}

// Rule — A lone transport-supplied default Accept header contributes no signed content.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_ignore_default_accept_rule(name, values, value, result)))]
pub fn relay_ignore_default_accept(name: &str, values: usize, value: Option<&[u8]>) -> bool {
    name == "accept"
        && values == 1
        && match value {
            Some(bytes) => {
                bytes.len() == 3 && bytes[0] == b'*' && bytes[1] == b'/' && bytes[2] == b'*'
            }
            None => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayNoncePlan {
    FileRead,
    CheckSettings,
    Settings,
    CheckWrite,
    FileWrite,
    Ordinary,
}

// Rule — File read precedes settings. Conditional-write classification is reached only when enabled.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_nonce_plan_rule(file_read, settings, writer_enabled, write, result)))]
pub fn relay_nonce_plan(
    file_read: bool,
    settings: Option<bool>,
    writer_enabled: bool,
    write: Option<bool>,
) -> RelayNoncePlan {
    if file_read {
        return RelayNoncePlan::FileRead;
    }
    match settings {
        None => return RelayNoncePlan::CheckSettings,
        Some(true) => return RelayNoncePlan::Settings,
        Some(false) => {}
    }
    if !writer_enabled {
        return RelayNoncePlan::Ordinary;
    }
    match write {
        None => RelayNoncePlan::CheckWrite,
        Some(true) => RelayNoncePlan::FileWrite,
        Some(false) => RelayNoncePlan::Ordinary,
    }
}

// Rule — Each receipt capability requires the exact original nonce prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_nonce_prefix_rule(nonce, prefix, result)))]
pub fn relay_nonce_prefix(nonce: &[u8], prefix: &[u8]) -> bool {
    if nonce.len() < prefix.len() {
        return false;
    }
    let mut offset = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant offset <= prefix.len() <= nonce.len(),
            forall |i: int| 0 <= i < offset ==> #[trigger] prefix@[i] == nonce@[i],
        decreases prefix.len() - offset
    ))]
    while offset < prefix.len() {
        if nonce[offset] != prefix[offset] {
            return false;
        }
        offset += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RelayRequestId<Id> {
    Keep(Id),
    Generate,
}

// Rule — Keep the exact request identity accepted by the receiver's normalizer or generate a new one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_request_id_rule(normalized, result)))]
pub fn relay_request_id<Id>(normalized: Option<Id>) -> RelayRequestId<Id> {
    match normalized {
        Some(id) => RelayRequestId::Keep(id),
        None => RelayRequestId::Generate,
    }
}
