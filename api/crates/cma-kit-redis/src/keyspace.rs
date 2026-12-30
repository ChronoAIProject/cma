#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("keyspace_spec.rs");

/// One address component, with no separators or wildcard characters.
#[derive(Clone)]
pub struct AddressPart(String);

impl AddressPart {
    // formal: core — The checked address grammar selects whether the original text may be allocated. | keyspace::valid_part
    pub fn parse(text: &str) -> Option<Self> {
        valid_part(text.as_bytes()).then(|| Self(text.to_owned()))
    }
}

// formal: blocked — Rust formatting joins two checked address components. | real_valkey_carries_only_scoped_bounded_discovery_and_recovers
pub(crate) fn channel(scope: &AddressPart, recipient: &AddressPart) -> String {
    format!("wake:v1:{}:{}", scope.0, recipient.0)
}

/// Check the byte length and alphabet of one address component.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures address_part_rule(bytes@, result)))]
pub fn valid_part(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(),
            1 <= bytes.len() <= 64,
            forall |i: int| 0 <= i < index ==> address_byte(#[trigger] bytes@[i]),
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        if !matches!(bytes[index], b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' | b'-' | b'_' | b'.') {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!address_byte(bytes@[index as int]));
            }
            return false;
        }
        index += 1;
    }
    true
}
