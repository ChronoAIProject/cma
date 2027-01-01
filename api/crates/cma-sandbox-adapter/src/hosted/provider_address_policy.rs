//! Bound and validate the original provider endpoint and creator text.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_address_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures provider_creator_rule(text, allowed)))]
pub fn provider_creator_allowed(text: &str) -> bool {
    let length = text.as_bytes().len();
    if length == 0 || length > 256 {
        return false;
    }
    let mut first = true;
    let mut trailing_space = false;
    let mut scalars = text.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 < length <= 256,
            length == text.spec_bytes().len(),
            provider_creator_prefix(text@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars), first, trailing_space),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars).len(),
    ))]
    loop {
        let Some(scalar) = scalars.next() else {
            return !trailing_space;
        };
        // Unicode General Category Cc consists of C0 and C1.
        if matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}') {
            return false;
        }
        trailing_space = scalar.is_whitespace();
        if first && trailing_space {
            return false;
        }
        first = false;
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures provider_address_text_rule(text, allowed)))]
pub fn provider_address_text_allowed(text: &str) -> bool {
    let bytes = text.as_bytes();
    let length = bytes.len();
    if length == 0 || length > 2_048 || (length >= 2 && bytes[0] == b'/' && bytes[1] == b'/') {
        return false;
    }
    let mut scalars = text.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 < length <= 2_048,
            length == text.spec_bytes().len(),
            bytes@ == text.spec_bytes(),
            !(length >= 2 && bytes@[0] == b'/' && bytes@[1] == b'/'),
            provider_address_prefix(text@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars)),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars).len(),
    ))]
    loop {
        let Some(scalar) = scalars.next() else {
            return true;
        };
        if matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}') || scalar.is_whitespace() {
            return false;
        }
    }
}
