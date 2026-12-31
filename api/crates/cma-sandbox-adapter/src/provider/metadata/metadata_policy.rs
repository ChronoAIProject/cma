#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("metadata_policy_spec.rs");

pub const LABEL_PREFIX: &str = "h.";
#[cfg_attr(verus_keep_ghost, verus_verify)]
const LABEL_HASH_LEN: usize = 43;

// Rule — Only exact URL-safe label identities starting with punctuation need
// the provider prefix. Decode only a prefixed value with that same identity.
#[cfg_attr(verus_keep_ghost, verus_spec(rewrite => ensures
    provider_metadata_label_rule(value@, decoding, rewrite),
))]
pub fn provider_metadata_label_rewrite(value: &[u8], decoding: bool) -> bool {
    let start = if decoding { 2 } else { 0 };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(LABEL_HASH_LEN == 43); }
    if value.len() != start + LABEL_HASH_LEN
        || (decoding && (value[0] != b'h' || value[1] != b'.'))
        || (value[start] != b'-' && value[start] != b'_')
    {
        return false;
    }
    let mut index = start;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            start <= index <= value.len(),
            start == if decoding { 2usize } else { 0usize },
            provider_metadata_label_shape(value@, decoding),
            forall |i: int| start <= i < index ==> provider_metadata_url_byte(#[trigger] value@[i]),
        decreases value.len() - index,
    ))]
    while index < value.len() {
        let byte = value[index];
        let allowed = (b'A' <= byte && byte <= b'Z') || (b'a' <= byte && byte <= b'z')
            || (b'0' <= byte && byte <= b'9') || byte == b'-' || byte == b'_';
        if !allowed {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(exists |i: int| start <= i < value@.len()
                    && !provider_metadata_url_byte(#[trigger] value@[i])) by {
                    assert(start <= index < value@.len());
                    assert(!provider_metadata_url_byte(value@[index as int]));
                }
            }
            return false;
        }
        index += 1;
    }
    true
}
