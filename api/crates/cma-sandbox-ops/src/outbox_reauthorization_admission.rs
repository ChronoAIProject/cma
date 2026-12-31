//! Exact stored replacement grant encodings and numeric bounds.

use crate::{
    outbox_claim_metadata::StoredField, outbox_debt_rules::outbox_claim_revision,
    outbox_stored_fields_rules::stored_signed_fence,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_reauthorization_admission_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmissionNumberRefusal {
    Admission,
    GenerationRange,
}

// Rule — A replacement grant row permits exactly the original four field names.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures admission_field_rule(name, allowed)))]
pub fn admission_field(name: &str) -> bool {
    name == "grant_id"
        || name == "scope_digest"
        || name == "granted_at_ms"
        || name == "token_generation"
}

// Rule — A stored admission time must be nonnegative and retain the exact stored value.
#[cfg_attr(verus_keep_ghost, verus_spec(decoded => ensures admission_time_rule(stored, decoded)))]
pub fn admission_time(stored: i64) -> Option<u64> {
    if stored < 0 {
        None
    } else {
        Some(stored as u64)
    }
}

// Rule — The optional BSON generation is missing or a strictly positive Int64.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_generation_rule(generation, result)))]
pub fn admission_generation(generation: StoredField<i64>) -> Result<Option<u64>, ()> {
    match generation {
        StoredField::Missing => Ok(None),
        StoredField::Value(value) => match outbox_claim_revision(Some(value)) {
            Some(positive) => Ok(Some(positive)),
            None => Err(()),
        },
        StoredField::Invalid => Err(()),
    }
}

// Rule — Encoding refuses an oversized admission time before checking the optional positive generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_numbers_rule(granted_at_ms, generation, result)))]
pub fn admission_numbers(
    granted_at_ms: u64,
    generation: Option<u64>,
) -> Result<(i64, Option<i64>), AdmissionNumberRefusal> {
    let Some(time) = stored_signed_fence(granted_at_ms) else {
        return Err(AdmissionNumberRefusal::Admission);
    };
    let generation = match generation {
        None => None,
        Some(0) => return Err(AdmissionNumberRefusal::Admission),
        Some(generation) => match stored_signed_fence(generation) {
            Some(signed) => Some(signed),
            None => return Err(AdmissionNumberRefusal::GenerationRange),
        },
    };
    Ok((time, generation))
}

// Rule — Encode every original byte as its high and low lowercase hexadecimal digits in order.
#[cfg_attr(verus_keep_ghost, verus_spec(encoded => requires value.len() <= usize::MAX / 2, ensures admission_encode_hex_rule(value, encoded)))]
pub fn admission_encode_hex(value: &[u8]) -> Vec<u8> {
    let mut encoded = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= value.len(), value.len() <= usize::MAX / 2,
            encoded@.len() == 2 * index,
            forall |i: int| 0 <= i < index ==> admission_hex_pair(#[trigger] value@[i], encoded@[2 * i], encoded@[2 * i + 1]),
        decreases value.len() - index,
    ))]
    while index < value.len() {
        let byte = value[index];
        let high = byte / 16;
        let low = byte % 16;
        let high = if high < 10 {
            b'0' + high
        } else {
            b'a' + (high - 10)
        };
        let low = if low < 10 {
            b'0' + low
        } else {
            b'a' + (low - 10)
        };
        encoded.push(high);
        encoded.push(low);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(admission_hex_pair(byte, encoded@[2 * index as int], encoded@[2 * index as int + 1]));
        }
        index += 1;
    }
    encoded
}

// Rule — Decode exactly N stored bytes from their complete canonical lowercase hexadecimal form.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_decode_hex_rule::<N>(text, result)))]
pub fn admission_decode_hex<const N: usize>(text: &[u8]) -> Option<[u8; N]> {
    if text.len() / 2 != N || text.len() % 2 != 0 {
        return None;
    }
    let mut output = [0; N];
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= N, N <= usize::MAX / 2, text.len() == 2 * N,
            forall |i: int| 0 <= i < index ==> admission_hex_pair(#[trigger] output@[i], text@[2 * i], text@[2 * i + 1]),
        decreases N - index,
    ))]
    while index < N {
        let first = text[2 * index];
        let second = text[2 * index + 1];
        let first_valid = (b'0' <= first && first <= b'9') || (b'a' <= first && first <= b'f');
        let second_valid = (b'0' <= second && second <= b'9') || (b'a' <= second && second <= b'f');
        if !first_valid || !second_valid {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!admission_ascii_hex(text@[2 * index as int]) || !admission_ascii_hex(text@[2 * index as int + 1]));
                assert(!admission_hex_text(text@)) by {
                    if admission_hex_text(text@) {
                        assert(admission_ascii_hex(text@[2 * index as int]));
                        assert(admission_ascii_hex(text@[2 * index as int + 1]));
                    }
                };
            }
            return None;
        }
        let high = if first <= b'9' {
            first - b'0'
        } else {
            first - b'a' + 10
        };
        let low = if second <= b'9' {
            second - b'0'
        } else {
            second - b'a' + 10
        };
        let decoded = 16 * high + low;
        output[index] = decoded;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(admission_hex_pair(output@[index as int], first, second));
        }
        index += 1;
    }
    Some(output)
}
