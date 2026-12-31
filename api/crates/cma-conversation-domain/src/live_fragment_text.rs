//! The part of a live message that was not sent yet.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("live_fragment_text_spec.rs");

// Rule — Borrow the exact rest of the text from a UTF-8 boundary, including an empty rest.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(suffix =>
    ensures live_fragment_suffix_rule(value, start, suffix),
))]
pub fn live_fragment_suffix(value: &str, start: usize) -> Option<&str> {
    if start > value.as_bytes().len() || !value.is_char_boundary(start) {
        return None;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        encode_utf8_valid_utf8(value@);
        assert(valid_utf8(value.spec_bytes()));
    }
    Some(value.split_at(start).1)
}
