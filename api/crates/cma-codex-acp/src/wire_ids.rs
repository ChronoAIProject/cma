#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("wire_ids_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_rule(receipt.spec_bytes(), result)))]
pub fn is_valid_receipt(receipt: &str) -> bool {
    let bytes = receipt.as_bytes();
    bytes.len() == 64 && bytes.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == lower_hex(*byte)))]
        |byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_digest_rule(digest.spec_bytes(), result)))]
pub fn is_valid_digest(digest: &str) -> bool {
    let bytes = digest.as_bytes();
    if bytes.len() != 67 || bytes[0] != b'v' || bytes[1] != b'1' || bytes[2] != b':' {
        return false;
    }
    let hex = &bytes[3..67];
    #[cfg(verus_keep_ghost)]
    proof! { assert(hex@ =~= bytes@.skip(3)); }
    hex.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == lower_hex(*byte)))]
        |byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures dispatch_key_rule(key.spec_bytes(), result)))]
pub fn is_valid_dispatch_key(key: &str) -> bool {
    let bytes = key.as_bytes();
    // Verus exposes the elements of an array literal for the prefix proof.
    #[allow(clippy::byte_char_slices)]
    let prefix = [
        b'c', b'm', b'a', b'-', b'p', b'r', b'o', b'm', b'p', b't', b'-', b'v', b'1', b'-',
    ];
    if bytes.len() != 78 {
        return false;
    }
    #[cfg(verus_keep_ghost)]
    proof! { assert(prefix@ =~= dispatch_prefix()); }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= 14, bytes.len() == 78, bytes@ == key.spec_bytes(), prefix@ == dispatch_prefix(),
            forall |i: int| 0 <= i < index ==> #[trigger] bytes@[i] == prefix@[i],
        decreases 14 - index
    ))]
    while index < 14 {
        if bytes[index] != prefix[index] {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(!(bytes@.take(14) =~= dispatch_prefix())) by {
                    if bytes@.take(14) =~= dispatch_prefix() {
                        assert(bytes@.take(14)[index as int] == dispatch_prefix()[index as int]);
                        assert(bytes@[index as int] == prefix@[index as int]);
                    }
                };
            }
            return false;
        }
        index += 1;
    }
    let hex = &bytes[14..78];
    #[cfg(verus_keep_ghost)]
    proof! { assert(hex@ =~= bytes@.skip(14)); }
    hex.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == hex_digit(*byte)))]
        |byte| byte.is_ascii_hexdigit(),
    )
}
