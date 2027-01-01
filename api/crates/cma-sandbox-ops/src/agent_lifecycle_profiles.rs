//! Private profile names must remain byte-for-byte stable on lifecycle replay.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_lifecycle_profiles_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const PROFILE_NAME_BYTES: usize = 80;
const _: () = assert!(PROFILE_NAME_BYTES == layer2_core::profiles::MAX_PROFILE_NAME_BYTES);

/// Keep the longest UTF-8 prefix of the Agent name that leaves room for the
/// entire suffix. The visible title and the operation key stay unchanged.
///
/// # Panics
/// Panics if the suffix alone exceeds the 80-byte profile limit.
// Rule — Keep the longest whole-character prefix and the exact suffix within 80 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires suffix.spec_bytes().len() <= 80,
    ensures display_name_rule(agent_name, suffix, result),
))]
pub fn display_name(agent_name: &str, suffix: &str) -> String {
    assert!(suffix.len() <= PROFILE_NAME_BYTES);
    let available = PROFILE_NAME_BYTES - suffix.len();
    let bytes = agent_name.as_bytes();
    let mut end = bytes.len().min(available);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        encode_utf8_valid_utf8(agent_name@);
        is_char_boundary_start_end_of_seq(bytes@);
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            bytes@ == agent_name.spec_bytes(),
            end <= available, end <= bytes.len(),
            is_char_boundary(bytes@, 0),
            forall |i: int| end < i <= available && i <= bytes.len()
                ==> !is_char_boundary(bytes@, i),
        decreases end
    ))]
    while !agent_name.is_char_boundary(end) {
        end -= 1;
    }

    let prefix = agent_name.split_at(end).0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        encode_utf8_concat(prefix@, suffix@);
    }
    let mut result = prefix.to_owned();
    result.push_str(suffix);
    result
}
