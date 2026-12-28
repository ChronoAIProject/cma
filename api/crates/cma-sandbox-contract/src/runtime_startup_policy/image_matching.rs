#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("image_matching_spec.rs");

// Rule — Compare every expected byte at the requested offset when the range fits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == image_bytes_match_at_rule(image@, offset as int, expected@)))]
pub fn image_bytes_match_at(image: &[u8], offset: usize, expected: &[u8]) -> bool {
    if offset > image.len() || expected.len() > image.len() - offset {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            offset <= image.len(),
            expected.len() <= image.len() - offset,
            index <= expected.len(),
            image_bytes_agree(image@, offset as int, expected@, index as int),
        decreases expected.len() - index
    ))]
    while index < expected.len() {
        if image[offset + index] != expected[index] {
            return false;
        }
        index += 1;
    }
    true
}
