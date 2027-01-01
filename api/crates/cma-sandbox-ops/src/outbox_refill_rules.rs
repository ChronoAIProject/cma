//! Admission and bounds for abandoned refill recovery.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_refill_rules_spec.rs");

// Rule — Read refill creators only inside a nonempty shard scope with a positive write limit.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures refill_scope_rule(buckets, limit, allowed)))]
pub fn refill_scope(buckets: &[u16], limit: u16) -> bool {
    !buckets.is_empty() && limit != 0
}

// Rule — A registry identity uses the complete lowercase, hyphenated UUID form.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures refill_creator_uuid_rule(identity, valid)))]
pub fn refill_creator_uuid(identity: &str) -> bool {
    // Uuid's Display uses the lowercase Hyphenated formatter (uuid/src/fmt.rs).
    let bytes = identity.as_bytes();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(bytes@ == identity.spec_bytes());
    }
    if bytes.len() != 36 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= bytes.len(), bytes.len() == 36,
        bytes@ == identity.spec_bytes(),
        forall|i: int| 0 <= i < index ==> refill_uuid_byte(i, #[trigger] bytes@[i]),
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        let valid = if matches!(index, 8 | 13 | 18 | 23) {
            byte == b'-'
        } else {
            matches!(byte, b'0'..=b'9' | b'a'..=b'f')
        };
        if !valid {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let spelling = identity.spec_bytes();
                assert(spelling == bytes@);
                assert(0 <= index < 36);
                assert(!refill_uuid_byte(index as int, spelling[index as int]));
                assert(!(forall|i: int| 0 <= i < 36 ==> refill_uuid_byte(i, #[trigger] spelling[i]))) by {
                    if forall|i: int| 0 <= i < 36 ==> refill_uuid_byte(i, #[trigger] spelling[i]) {
                        assert(refill_uuid_byte(index as int, spelling[index as int]));
                    }
                };
            }
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A creator is departed only after the membership read confirms expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(departed => ensures refill_departure_rule(expired, departed)))]
pub fn refill_departure(expired: Option<bool>) -> bool {
    expired == Some(true)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RefillPayload {
    PoolClaim { prepared: bool, claim_key: String },
    Other,
}

// Rule — Only the actual stored pool claim and its original origin may enter refill qualification.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refill_claim_source_rule(origin, payload, result)))]
pub fn refill_claim_source<O>(
    origin: Option<O>,
    payload: RefillPayload,
) -> Option<(O, bool, String)> {
    match (origin, payload) {
        (
            Some(origin),
            RefillPayload::PoolClaim {
                prepared,
                claim_key,
            },
        ) => Some((origin, prepared, claim_key)),
        _ => None,
    }
}

// Rule — Derive the guard key only after reading a stored creator string and a prepared refill flag.
#[cfg_attr(verus_keep_ghost, verus_spec(check => ensures refill_prepared_creator_rule(creator, prepared, check)))]
pub fn refill_prepared_creator(creator: Option<&str>, prepared: bool) -> bool {
    creator.is_some() && prepared
}

// Rule — A successful write consumes one place and the pass ends at the last place.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures refill_after_activation_rule(remaining, next)))]
pub fn refill_after_activation(remaining: u16) -> Option<u16> {
    if remaining > 1 {
        Some(remaining - 1)
    } else {
        None
    }
}
