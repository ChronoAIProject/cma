#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("bounded_text_spec.rs");

/// Validate a nonempty UTF-8 value against a byte limit and its edge policy.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == bounded_text_rule(value@, maximum, trimmed)))]
pub fn valid(value: &str, maximum: usize, trimmed: bool) -> bool {
    let bytes = value.as_bytes();
    let len = bytes.len();
    if len == 0 || len > maximum {
        return false;
    }

    let mut first = true;
    let mut trailing_space = false;
    let mut scalars = value.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            len == value.spec_bytes().len(),
            0 < len <= maximum,
            bounded_text_prefix(
                value@,
                vstd::std_specs::iter::IteratorSpec::remaining(&scalars),
                trimmed, first, trailing_space,
            ),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars).len()
    ))]
    loop {
        let Some(scalar) = scalars.next() else {
            return !trailing_space;
        };
        // Unicode General Category Cc is exactly these two ranges.
        if matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}') {
            return false;
        }
        trailing_space = trimmed && scalar.is_whitespace();
        if first && trailing_space {
            return false;
        }
        first = false;
    }
}

/// A wire identity may have surrounding whitespace but cannot be blank or contain controls.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_text_rule(value@, maximum, result)))]
pub fn valid_owner_text(value: &str, maximum: usize) -> bool {
    let bytes = value.as_bytes();
    let len = bytes.len();
    if len == 0 || len > maximum {
        return false;
    }

    let mut nonblank = false;
    let mut scalars = value.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            len == value.spec_bytes().len(),
            0 < len <= maximum,
            owner_text_prefix(value@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars), nonblank),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars).len()
    ))]
    loop {
        let Some(scalar) = scalars.next() else {
            return nonblank;
        };
        // Unicode General Category Cc is exactly these two ranges.
        if matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}') {
            return false;
        }
        nonblank |= !scalar.is_whitespace();
    }
}
