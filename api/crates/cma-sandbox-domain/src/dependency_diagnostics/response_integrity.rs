//! Keep only the name of the source of a rejected proof.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("response_integrity_spec.rs");

// Rule — Only a name without a path separator is kept. Any other text becomes empty.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures bare_file_name_rule(name, kept)))]
pub fn bare_file_name(name: &'static str) -> &'static str {
    let bytes = name.as_bytes();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= bytes@.len(),
            bytes@ == vstd::utf8::encode_utf8(name@),
            forall |i: int| 0 <= i < index ==> !path_separator(#[trigger] bytes@[i]),
        decreases bytes@.len() - index,
    ))]
    while index < bytes.len() {
        if bytes[index] == b'/' || bytes[index] == b'\\' {
            return "";
        }
        index += 1;
    }
    name
}
