//! Read the identity carried by a persisted lifecycle claim token.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("claim_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimToken {
    pub separator: usize,
    pub fence: u64,
}

// Rule — Take a nonempty holder before the last colon and the exact positive i64 fence after it. The fence may start with a plus sign and include leading zeros.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_token_rule(token@, result)))]
pub fn claim_token(token: &[u8]) -> Option<ClaimToken> {
    if token.len() < 8
        || token[0] != b'c'
        || token[1] != b'l'
        || token[2] != b'a'
        || token[3] != b'i'
        || token[4] != b'm'
        || token[5] != b':'
    {
        return None;
    }
    let mut end = token.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            7 <= end <= token.len(),
            claim_prefix(token@),
            forall |i: int| end <= i < token.len() ==> #[trigger] token@[i] != b':',
        decreases end,
    ))]
    while end > 7 && token[end - 1] != b':' {
        end -= 1;
    }
    if end == 7 {
        return None;
    }
    let separator = end - 1;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall |other: int| token_separator(token@, other) implies other == separator by {
            if other < separator {
                assert(token@[separator as int] != b':');
            } else if other > separator {
                assert(token@[other] != b':');
            }
        }
    }
    let start = if end < token.len() && token[end] == b'+' {
        end + 1
    } else {
        end
    };
    if start == token.len() {
        return None;
    }
    let mut index = start;
    let mut fence = 0_u64;
    let limit = i64::MAX as u128;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            token_separator(token@, separator as int),
            forall |other: int| token_separator(token@, other) ==> other == separator,
            start == digits_start(token@, separator as int),
            start < token.len(),
            start <= index <= token.len(),
            limit == i64::MAX as u128,
            claim_digits(token@, start as int, index as int),
            fence as int == bounded_decimal(token@, start as int, index as int),
        decreases token.len() - index,
    ))]
    while index < token.len() {
        let digit = token[index];
        if !digit.is_ascii_digit() {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!claim_digits(token@, start as int, token.len() as int));
            }
            return None;
        }
        fence = ((u128::from(fence) * 10 + u128::from(digit - b'0')).min(limit + 1)) as u64;
        index += 1;
    }
    if fence == 0 || fence > i64::MAX as u64 {
        return None;
    }
    Some(ClaimToken { separator, fence })
}

// Rule — Give the number of the exact persisted claim token, if it names a nonempty holder and positive signed fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_fence_rule(token.spec_bytes(), result)))]
pub fn claim_fence(token: &str) -> Option<u64> {
    match claim_token(token.as_bytes()) {
        Some(claim) => Some(claim.fence),
        None => None,
    }
}
