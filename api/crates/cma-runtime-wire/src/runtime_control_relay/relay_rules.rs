#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("relay_rules_spec.rs");

use super::SCRIPT;
use crate::stale_turn::relay_bytes_equal;

// Retained previous relay script digests for rolling upgrades across replicas.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RETAINED_SCRIPT_SHA256: [[u8; 32]; 2] = [
    [
        0x50, 0xb1, 0xc2, 0x36, 0x01, 0x00, 0x50, 0xec, 0x95, 0x7e, 0xce, 0xc7, 0xce, 0x6b, 0x52,
        0xcc, 0x79, 0xed, 0xb5, 0x8e, 0x2e, 0xaa, 0xfe, 0xfd, 0x3d, 0xa7, 0xb9, 0x04, 0x3b, 0x21,
        0x30, 0x32,
    ],
    [
        0xe5, 0x95, 0x83, 0x5b, 0x63, 0x14, 0xff, 0x07, 0x70, 0xfd, 0xf9, 0x78, 0x17, 0xd6, 0x92,
        0x02, 0x95, 0xea, 0x38, 0x4a, 0x5a, 0xc3, 0xbf, 0xdd, 0x04, 0x76, 0xb9, 0x0c, 0x81, 0xb7,
        0x9a, 0x4f,
    ],
];

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RelayArguments<'a> {
    Native,
    Legacy(&'a [u8]),
    Rejected,
}

// Rule — A relay command is one of two exact NUL-delimited vectors with no extra argument.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_arguments_rule(bytes@, result)))]
pub fn relay_arguments(bytes: &[u8]) -> RelayArguments<'_> {
    let native: &[u8] = b"/usr/local/bin/layer4-runtime\0--relay\x009090\0";
    let legacy: &[u8] = b"/usr/bin/python3\0-I\0-u\0-c\0";
    if relay_bytes_equal(bytes, native) {
        return RelayArguments::Native;
    }
    if bytes.len() <= legacy.len() || bytes[bytes.len() - 1] != 0 {
        return RelayArguments::Rejected;
    }
    if !relay_bytes_equal(&bytes[..legacy.len()], legacy) {
        return RelayArguments::Rejected;
    }
    let first = legacy.len();
    let last = bytes.len() - 1;
    let script = &bytes[first..last];
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant first == legacy_relay_prefix().len(),
            last == bytes@.len() - 1,
            first <= last,
            bytes@.take(first as int) == legacy_relay_prefix(),
            bytes@[last as int] == 0,
            bytes@ != native_relay_command(),
            script@ == bytes@.subrange(first as int, last as int),
            forall |i: int| 0 <= i < index ==> #[trigger] script@[i] != 0,
    ))]
    for index in 0..script.len() {
        if script[index] == 0 {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(bytes@[first + index] == 0); }
            return RelayArguments::Rejected;
        }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall |i: int| first <= i < last implies #[trigger] bytes@[i] != 0 by {
            assert(script@[i - first] == bytes@[i]);
        }
    }
    RelayArguments::Legacy(script)
}

// Rule — A legacy relay script is the current source or one of the retained digest entries.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures legacy_relay_rule(script@, current@, observed, accepted)))]
pub fn legacy_script_allowed(script: &[u8], current: &[u8], observed: Option<&[u8; 32]>) -> bool {
    if relay_bytes_equal(script, current) {
        return true;
    }
    match observed {
        Some(digest) => {
            relay_bytes_equal(digest, &RETAINED_SCRIPT_SHA256[0])
                || relay_bytes_equal(digest, &RETAINED_SCRIPT_SHA256[1])
        }
        None => false,
    }
}

// Rule — Recognize a native or current relay exactly, and hash only the isolated legacy script argument.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires relay_digest_ready(bytes, hash),
    ensures relay_command_admission(bytes, hash, result),
))]
pub fn relay_matches_with<'a>(bytes: &'a [u8], hash: impl FnOnce(&'a [u8]) -> [u8; 32]) -> bool {
    match relay_arguments(bytes) {
        RelayArguments::Native => true,
        RelayArguments::Rejected => false,
        RelayArguments::Legacy(script) => {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(valid_legacy_relay_script(bytes@, script@)); }
            let current = SCRIPT.as_bytes();
            if legacy_script_allowed(script, current, None) {
                return true;
            }
            let digest = hash(script);
            let accepted = legacy_script_allowed(script, current, Some(&digest));
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(hash.ensures((script,), digest));
                assert(legacy_relay_rule(script@, current@, Some(&digest), accepted));
            }
            accepted
        }
    }
}
