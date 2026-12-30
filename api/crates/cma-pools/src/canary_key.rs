//! Server-owned operation and child profile keys for runtime canary admission.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("canary_key_spec.rs");

#[allow(unused_imports)]
use crate::proof_annotations::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
const OPERATION_PREFIX: &str = "runtime-canary/";
#[cfg_attr(verus_keep_ghost, verus_verify)]
const INTERNAL_KEY_BYTES: usize = 256;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const PROFILE_SEPARATOR: &str = ":";
#[cfg_attr(verus_keep_ghost, verus_verify)]
const KEY_PADDING: &str = ".";
#[cfg(test)]
const OPERATION_ID_BYTES: usize = 32;

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures reserved_canary_key(key, r)))]
pub fn is_reserved(key: &str) -> bool {
    let bytes = key.as_bytes();
    bytes.len() == INTERNAL_KEY_BYTES
        && bytes[0] == b'r'
        && bytes[1] == b'u'
        && bytes[2] == b'n'
        && bytes[3] == b't'
        && bytes[4] == b'i'
        && bytes[5] == b'm'
        && bytes[6] == b'e'
        && bytes[7] == b'-'
        && bytes[8] == b'c'
        && bytes[9] == b'a'
        && bytes[10] == b'n'
        && bytes[11] == b'a'
        && bytes[12] == b'r'
        && bytes[13] == b'y'
        && bytes[14] == b'/'
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures canary_key_parse(key, r)))]
pub fn operation_id(key: &str) -> Option<&str> {
    if !is_reserved(key) {
        return None;
    }
    let bytes = key.as_bytes();
    let mut i = 15;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        reserved_canary_key(key, true), bytes@ == key.spec_bytes(), bytes.len() == 256,
        15 <= i <= 47, forall |j: int| 15 <= j < i ==> crate::runtime_pointer::hex_digit(#[trigger] bytes@[j]),
        decreases 47 - i
    ))]
    while i < 47 {
        let byte = bytes[i];
        if !byte.is_ascii_digit() && !(b'a'..=b'f').contains(&byte) {
            return None;
        }
        i += 1;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        reserved_canary_key(key, true), bytes@ == key.spec_bytes(), bytes.len() == 256,
        47 <= i <= 256, forall |j: int| 15 <= j < 47 ==> crate::runtime_pointer::hex_digit(#[trigger] bytes@[j]),
        forall |j: int| 47 <= j < i ==> #[trigger] bytes@[j] == 46,
        decreases 256 - i
    ))]
    while i < 256 {
        if bytes[i] != b'.' {
            return None;
        }
        i += 1;
    }
    proof! {
        let input = key.spec_bytes();
        vstd::utf8::encode_utf8_valid_utf8(key@);
        assert(crate::runtime_pointer::hex_digit(input[15]));
        assert(input[47] == 46);
        vstd::utf8::is_char_boundary_iff_not_is_continuation_byte(input, 15);
        vstd::utf8::is_char_boundary_iff_not_is_continuation_byte(input, 47);
    }
    let (head, _) = key.split_at(47);
    proof! {
        assert(head.spec_bytes()[15] == key.spec_bytes()[15]);
        vstd::utf8::encode_utf8_valid_utf8(head@);
        vstd::utf8::is_char_boundary_iff_not_is_continuation_byte(head.spec_bytes(), 15);
    }
    let (_, id) = head.split_at(15);
    proof! {
        assert(id.spec_bytes() =~= key.spec_bytes().subrange(15, 47));
        assert(canary_key_parse(key, Some(id)));
    }
    Some(id)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures canary_profile_key(operation_id, kind, result)))]
pub fn profile_key(operation_id: &str, kind: &str) -> String {
    let mut key = "runtime-canary-profile:".to_owned();
    key.push_str(operation_id);
    key.push_str(PROFILE_SEPARATOR);
    key.push_str(kind);
    key
}

/// Pad the runtime canary namespace and operation ID to the stored key width.
/// The ID must fit. The admission writer supplies the 32-byte generated ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires id.spec_bytes().len() <= 241,
    ensures canary_admission_key(id, result),
))]
pub fn admission_key(id: &str) -> String {
    let mut key = OPERATION_PREFIX.to_owned();
    key.push_str(id);
    let width = key.as_str().len();
    proof! {
        reveal_strlit("runtime-canary/");
        reveal_strlit(".");
        assert("."@ =~= seq!['.']);
        vstd::utf8::encode_utf8_concat("runtime-canary/"@, id@);
        assert(vstd::utf8::encode_utf8("runtime-canary/"@).len() == 15) by (compute);
    }
    let mut remaining = INTERNAL_KEY_BYTES - width;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant remaining + id.spec_bytes().len() <= 241,
            key@.len() + remaining == "runtime-canary/"@.len() + id@.len() + 241 - id.spec_bytes().len(),
            key@.take("runtime-canary/"@.len() + id@.len() as int) =~= "runtime-canary/"@ + id@,
            forall |i: int| "runtime-canary/"@.len() + id@.len() <= i < key@.len() ==> #[trigger] key@[i] == '.',
            "."@ =~= seq!['.'],
        decreases remaining,
    ))]
    while remaining > 0 {
        proof_decl! { let ghost previous = key@; }
        key.push_str(KEY_PADDING);
        proof! { assert(key@ =~= previous.push('.')); }
        remaining -= 1;
    }
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canary_keys_are_outside_public_admission_and_child_keys_are_bounded() {
        let id = "d".repeat(OPERATION_ID_BYTES);
        let key = admission_key(&id);
        assert_eq!(operation_id(&key), Some(id.as_str()));
        assert!(!cma_types::operation::valid_idempotency_key(key.as_bytes()));
        assert!(!is_reserved(&format!("{OPERATION_PREFIX}{id}")));
        let mut damaged = key;
        damaged.pop();
        damaged.push('!');
        assert!(is_reserved(&damaged));
        assert_eq!(operation_id(&damaged), None);
        for kind in ["agent", "workspace", "sandbox"] {
            let key = profile_key(&id, kind);
            assert!(key.len() < 256);
            assert_eq!(key, format!("runtime-canary-profile:{id}:{kind}"));
        }
    }
}
