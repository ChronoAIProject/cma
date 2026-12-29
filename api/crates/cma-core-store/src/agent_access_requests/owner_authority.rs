#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("owner_authority_spec.rs");

use runtime_proofs::*;

mod runtime_proofs {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($step:tt)*) => {};
    }
    pub(super) use proof;
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PERSONAL_PREFIX: [u8; 9] = [b'p', b'e', b'r', b's', b'o', b'n', b'a', b'l', b':'];
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const API_PREFIX: [u8; 10] = [b'o', b'w', b'n', b'e', b'r', b'-', b'a', b'p', b'i', b':'];

/// The byte sequences that encode Unicode control characters in a Rust string.
#[cfg_attr(verus_keep_ghost, verus_spec(clean => ensures control_free_text(bytes@, clean)))]
pub fn is_control_free(bytes: &[u8]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(),
            forall |k: int| 0 <= k < index ==> !encoded_control_at(bytes@, k),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if byte < 32
            || byte == 127
            || (byte == 194 && index + 1 < bytes.len() && matches!(bytes[index + 1], 128..=159))
        {
            proof! {
                assert(encoded_control_at(bytes@, index as int));
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures authority_prefix_matches(value@, prefix@, matches)))]
pub fn begins_with(value: &[u8], prefix: &[u8]) -> bool {
    if prefix.len() > value.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= prefix.len(), prefix.len() <= value.len(),
            forall |i: int| 0 <= i < index ==> value@[i] == prefix@[i],
        decreases prefix.len() - index
    ))]
    while index < prefix.len() {
        if value[index] != prefix[index] {
            return false;
        }
        index += 1;
    }
    true
}

/// The fixed-width owner API identifier directly precedes the decimal expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures owner_api_identifier(bytes@, valid)))]
pub fn has_api_identifier(bytes: &[u8]) -> bool {
    if bytes.len() < 75 || bytes[74] != b':' {
        return false;
    }
    let mut index = 10;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 10 <= index <= 74 < bytes.len(), bytes@[74] == b':',
            forall |i: int| 10 <= i < index ==> crate::rules::lower_hex_digit(bytes@[i]),
        decreases 74 - index
    ))]
    while index < 74 {
        if !matches!(bytes[index], b'0'..=b'9' | b'a'..=b'f') {
            return false;
        }
        index += 1;
    }
    true
}

/// Parse the exact positive decimal range accepted by Rust's u64 parser.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures positive_u64_decimal_suffix(bytes@, offset, valid)))]
pub fn positive_decimal_at(bytes: &[u8], offset: usize) -> bool {
    if offset >= bytes.len() {
        return false;
    }
    let start = if bytes[offset] == b'+' {
        offset + 1
    } else {
        offset
    };
    let mut index = start;
    let mut value = 0u128;

    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            offset < bytes.len(), start as int == numeral_start(bytes@, offset as int),
            start <= index <= bytes.len(), value <= u64::MAX,
            value as nat == numeral_value(bytes@, start as int, index as int),
            forall |i: int| start <= i < index ==> decimal_digit(bytes@[i]),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !matches!(byte, b'0'..=b'9') {
            return false;
        }
        let next = value * 10 + u128::from(byte - b'0');
        proof! {
            assert(numeral_value(bytes@, start as int, index as int + 1) == next);
        }
        if next > u128::from(u64::MAX) {
            proof! {
                proof fn numeral_value_grows(bytes: Seq<u8>, start: int, split: int, end: int)
                    requires 0 <= start <= split <= end <= bytes.len(),
                    ensures numeral_value(bytes, start, split) <= numeral_value(bytes, start, end),
                    decreases end - split,
                {
                    if split < end {
                        numeral_value_grows(bytes, start, split, end - 1);
                    }
                }
                numeral_value_grows(bytes@, start as int, index as int + 1, bytes@.len() as int);
            }
            return false;
        }
        value = next;
        index += 1;
    }
    value > 0
}

/// A stored owner may use a direct personal or owner API authority.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures owner_authority_matches(policy_revision, grant_revision, replay_principal, id@, accepted)))]
pub fn owner_authority_allows(
    policy_revision: u64,
    grant_revision: Option<u64>,
    replay_principal: bool,
    id: &[u8],
) -> bool {
    if policy_revision == 0 || grant_revision.is_some() || replay_principal || !is_control_free(id)
    {
        return false;
    }
    (begins_with(id, &PERSONAL_PREFIX) && id.len() > 9)
        || (begins_with(id, &API_PREFIX) && has_api_identifier(id) && positive_decimal_at(id, 75))
}
