#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("decimal_cursor_spec.rs");

/// Rule — Decode zero or an unpadded sequence of ASCII decimal digits whose value fits in u64.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures decimal_cursor_rule(bytes@, result)))]
pub fn parse_decimal_bytes(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() || (bytes.len() > 1 && bytes[0] == b'0') {
        return None;
    }

    let mut parsed = 0_u64;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            bytes.len() > 0,
            bytes.len() == 1 || bytes@[0] != b'0',
            index <= bytes.len(),
            decimal_value(bytes@, index as int, parsed as int) == decimal_value(bytes@, 0, 0),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !byte.is_ascii_digit() {
            return None;
        }
        let next = u128::from(parsed) * 10 + u128::from(byte - b'0');
        if next > u128::from(u64::MAX) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn decimal_never_shrinks(bytes: Seq<u8>, start: int, prefix: int)
                    requires 0 <= start <= bytes.len(), prefix >= 0
                    ensures decimal_value(bytes, start, prefix).is_some()
                        ==> decimal_value(bytes, start, prefix).unwrap() >= prefix
                    decreases bytes.len() - start
                {
                    if start < bytes.len() && 48 <= bytes[start] <= 57 {
                        decimal_never_shrinks(bytes, start + 1, prefix * 10 + bytes[start] as int - 48);
                    }
                }
                decimal_never_shrinks(bytes@, index as int + 1, next as int);
            }
            return None;
        }
        parsed = next as u64;
        index += 1;
    }
    Some(parsed)
}

// Rule — Decode the input string's complete byte representation as a canonical decimal cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures decimal_string_rule(value, result)))]
pub fn parse_decimal(value: &str) -> Option<u64> {
    parse_decimal_bytes(value.as_bytes())
}

// Rule — A Responses ID carries a nonempty agt_ identifier and a positive canonical decimal turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == response_id_fields_rule(agent, turn)))]
pub fn response_id_fields<'a>(agent: &'a str, turn: &str) -> Option<(&'a str, u64)> {
    let bytes = agent.as_bytes();
    if bytes.len() <= 4
        || bytes[0] != b'a'
        || bytes[1] != b'g'
        || bytes[2] != b't'
        || bytes[3] != b'_'
    {
        return None;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(bytes@.take(4) =~= seq![b'a', b'g', b't', b'_']); }
    let turn = parse_decimal(turn)?;
    if turn == 0 {
        return None;
    }
    Some((agent, turn))
}
