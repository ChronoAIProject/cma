//! Check the digest format used by runtime pointers and pinned image references.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures crate::runtime_pointer::digest_bytes_rule(bytes@, r)))]
pub fn digest_bytes(bytes: &[u8]) -> bool {
    if bytes.len() != 71
        || bytes[0] != b's'
        || bytes[1] != b'h'
        || bytes[2] != b'a'
        || bytes[3] != b'2'
        || bytes[4] != b'5'
        || bytes[5] != b'6'
        || bytes[6] != b':'
    {
        return false;
    }
    let mut index = 7;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes.len() == 71, 7 <= index <= 71,
            crate::runtime_pointer::digest_prefix(bytes@),
            forall |i: int| 7 <= i < index ==> crate::runtime_pointer::hex_digit(#[trigger] bytes@[i]),
        decreases 71 - index,
    ))]
    while index < 71 {
        let byte = bytes[index];
        if !byte.is_ascii_digit() && !(b'a'..=b'f').contains(&byte) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures crate::released_runtime::pinned_image_rule(image, r)))]
pub fn pinned_image(image: &str) -> bool {
    let bytes = image.as_bytes();
    if bytes.len() <= 72 {
        return false;
    }
    let separator = bytes.len() - 72;
    bytes[separator] == b'@' && digest_bytes(&bytes[separator + 1..])
}
