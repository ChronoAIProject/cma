//! The pinned upstream controller stamps this tracking label on every Pod,
//! including unclaimed warm members. Claim metadata reconciliation preserves it.
//! A hash is a discovery hint only; the Sandbox owner UID establishes identity.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pods_spec.rs");

pub const TRACKING_LABEL: &str = "agents.x-k8s.io/sandbox-name-hash";

/// Render the name hint used by the Kubernetes Agent Sandbox controller.
/// kubernetes-sigs/agent-sandbox controllers.NameHash uses 32-bit FNV-1a.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures tracking_name_hash_rule(name.spec_bytes(), result@),
))]
pub fn name_hash(name: &str) -> String {
    let bytes = name.as_bytes();
    let mut hash = 2_166_136_261u32;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(),
            hash == tracking_name_hash(bytes@.take(index as int)),
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        let mixed = hash ^ u32::from(bytes[index]);
        let product = u64::from(mixed) * 16_777_619u64;
        hash = (product % 4_294_967_296u64) as u32;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(bytes@.take(index as int + 1).drop_last() =~= bytes@.take(index as int));
            assert(bytes@.take(index as int + 1).last() == bytes@[index as int]);
            reveal_with_fuel(tracking_name_hash, 2);
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(bytes@.take(index as int) =~= bytes@);
    }

    let places = [
        268_435_456u32,
        16_777_216,
        1_048_576,
        65_536,
        4_096,
        256,
        16,
        1,
    ];
    let mut output = String::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= 8,
            places@ =~= tracking_hex_places(),
            hash == tracking_name_hash(name.spec_bytes()),
            output@ =~= tracking_hash_text(hash).take(index as int),
        decreases 8 - index,
    ))]
    while index < 8 {
        let place = places[index];
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(place > 0);
        }
        let digit = ((hash / place) % 16) as u8;
        let ascii = if digit < 10 {
            b'0' + digit
        } else {
            b'a' + (digit - 10)
        };
        output.push(ascii as char);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(output@[index as int] == tracking_hex_digit((hash as int / place as int) % 16));
            assert(output@ =~= tracking_hash_text(hash).take(index as int + 1));
        }
        index += 1;
    }
    output
}

#[cfg(test)]
#[allow(dead_code)]
pub(super) fn selector(name: &str) -> String {
    format!("{TRACKING_LABEL}={}", name_hash(name))
}

#[cfg(test)]
mod tests {
    #[test]
    fn matches_upstream_fnv1a_fixed_width_hex() {
        for (name, expected) in [("", "811c9dc5"), ("hello", "4f9f2cab"), ("a", "e40c292c")] {
            assert_eq!(super::name_hash(name), expected);
        }
    }
}
