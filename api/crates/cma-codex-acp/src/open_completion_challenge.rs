#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("open_completion_challenge_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures server_name_rule(name.spec_bytes(), result)))]
pub fn is_valid_server_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty() && bytes.len() <= 64 && bytes.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == server_name_byte(*byte)))]
        |byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'_' | b'-'),
    )
}

/// Check the challenge supplied to an open-completion request.
// Rule — Accept exactly 16 through 128 UTF-8 bytes, each an ASCII letter, digit, underscore, or hyphen.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == open_completion_challenge_rule(challenge.spec_bytes())))]
pub fn is_valid_open_completion_challenge(challenge: &str) -> bool {
    let bytes = challenge.as_bytes();
    (16..=128).contains(&bytes.len())
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(accepted: bool => ensures accepted == open_completion_challenge_byte(*byte)))]
            |byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'_' | b'-'),
        )
}
