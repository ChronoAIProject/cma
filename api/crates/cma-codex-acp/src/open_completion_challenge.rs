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

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_servers_rule(servers, result)))]
pub fn valid_binding_servers(servers: &[(&str, Option<&str>)]) -> bool {
    if servers.len() > 32 {
        return false;
    }
    let mut protected = false;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= servers.len() <= 32,
            valid_binding_prefix(servers@, index as int),
            protected == protected_binding_prefix(servers@, index as int),
        decreases servers.len() - index
    ))]
    while index < servers.len() {
        let (name, transport) = servers[index];
        if !is_valid_server_name(name) {
            return false;
        }
        let mut earlier = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant earlier <= index < servers.len(), name == servers@[index as int].0,
                forall |i: int| 0 <= i < earlier ==> (#[trigger] servers@[i]).0@ != name@,
            decreases index - earlier
        ))]
        while earlier < index {
            if servers[earlier].0 == name {
                return false;
            }
            earlier += 1;
        }
        if matches!(transport, Some(kind) if kind == "http")
            && (name == "cma_access" || name == "cmaeg" || name == "cma_channel")
        {
            protected = true;
        }
        index += 1;
    }
    protected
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
