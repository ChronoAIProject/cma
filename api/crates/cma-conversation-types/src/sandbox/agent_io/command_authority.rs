//! Namespace and operation selection on the retained command authority.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("command_authority_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const STARTUP_COMMAND_AUTHORITY_PREFIX: &str = "agent-startup:";
/// Authority of a command admitted under an owner's Guild launch grant. The
/// grant id follows the prefix.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const GUILD_LAUNCH_AUTHORITY_PREFIX: &str = "guild-launch:";

// Rule — Match exactly the complete supplied prefix at the start of the authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_prefix_rule(authority@, prefix@, result)))]
pub fn authority_prefix(authority: &[u8], prefix: &[u8]) -> bool {
    if authority.len() < prefix.len() {
        return false;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= prefix.len() <= authority.len(),
            forall|i: int| 0 <= i < index ==> authority@[i] == prefix@[i],
        decreases prefix.len() - index,
    ))]
    while index < prefix.len() {
        if authority[index] != prefix[index] {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Select the original suffix offset for a Guild launch authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_authority_suffix_rule(authority@, result)))]
pub fn guild_authority_suffix(authority: &[u8]) -> Option<usize> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("guild-launch:");
    }
    let prefix = GUILD_LAUNCH_AUTHORITY_PREFIX.as_bytes();
    if authority_prefix(authority, prefix) {
        Some(prefix.len())
    } else {
        None
    }
}

// Rule — Recognize the Agent startup namespace independently of the operation suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_authority_present_rule(authority@, result)))]
pub fn startup_authority_present(authority: &[u8]) -> bool {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("agent-startup:");
    }
    authority_prefix(authority, STARTUP_COMMAND_AUTHORITY_PREFIX.as_bytes())
}

// Rule — Select the original startup operation only when the authority ends with 64 lowercase hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_operation_suffix_rule(authority@, result)))]
pub fn startup_operation_suffix(authority: &[u8]) -> Option<usize> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("agent-startup:");
    }
    let prefix = STARTUP_COMMAND_AUTHORITY_PREFIX.as_bytes();
    if !authority_prefix(authority, prefix) {
        return None;
    }
    let start = prefix.len();
    if authority.len() - start != 64 {
        return None;
    }

    let mut index = start;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            start == startup_namespace().len(),
            authority_prefix_rule(authority@, startup_namespace(), true),
            start <= index <= authority.len(),
            authority.len() - start == 64,
            forall|i: int| start <= i < index ==> lower_hex_byte(authority@[i]),
        decreases authority.len() - index,
    ))]
    while index < authority.len() {
        let byte = authority[index];
        if !matches!(byte, b'0'..=b'9' | b'a'..=b'f') {
            return None;
        }
        index += 1;
    }
    Some(start)
}
