#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("answer_context_spec.rs");

/// Validate the retained turn and answer coordinates before publication or binding.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures answer_context_coordinates_rule(turn, answer, valid)))]
pub fn answer_context_coordinates_valid(turn: u64, answer: u64) -> bool {
    turn != 0 && answer > turn && answer <= i64::MAX as u64
}

/// Read the canonical base-ten form stored in answer command metadata.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures answer_sequence_decimal_rule(input@, result)))]
pub fn parse_answer_sequence(input: &str) -> Option<u64> {
    let bytes = input.as_bytes();
    if bytes.is_empty() || bytes[0] == b'0' && bytes.len() > 1 {
        return None;
    }

    let mut index = 0;
    let mut value = 0u64;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(),
            bytes@ == vstd::utf8::encode_utf8(input@),
            decimal_has_canonical_start(bytes@),
            decimal_digits(bytes@, index as nat),
            value as int == answer_decimal_value(bytes@, index as nat),
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !byte.is_ascii_digit() {
            return None;
        }
        let digit = (byte - b'0') as u64;
        if value > (u64::MAX - digit) / 10 {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn decimal_value_keeps_prefix(bytes: Seq<u8>, prefix: nat, end: nat)
                    requires prefix <= end <= bytes.len(), decimal_digits(bytes, end),
                    ensures 0 <= answer_decimal_value(bytes, prefix) <= answer_decimal_value(bytes, end),
                    decreases end,
                {
                    reveal_with_fuel(answer_decimal_value, 2);
                    if end > 0 {
                        let prior = (end - 1) as nat;
                        assert(b'0' <= bytes[prior as int] <= b'9');
                        decimal_value_keeps_prefix(bytes, if prefix < end { prefix } else { prior }, prior);
                    }
                }
                let prefix = index as nat + 1;
                reveal_with_fuel(answer_decimal_value, 2);
                if decimal_digits(bytes@, bytes@.len()) {
                    decimal_value_keeps_prefix(bytes@, prefix, bytes@.len());
                }
            }
            return None;
        }
        let next = 10 * value + digit;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal_with_fuel(answer_decimal_value, 2);
            assert(decimal_digits(bytes@, index as nat + 1));
        }
        value = next;
        index += 1;
    }
    Some(value)
}
