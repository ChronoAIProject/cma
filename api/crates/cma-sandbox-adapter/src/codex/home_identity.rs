#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_identity_spec.rs");

// Rule — A slot or skill ID has at least one byte and uses the provider's ASCII alphabet.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures codex_home_component_rule(bytes, allowed)))]
pub fn codex_home_component(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(allowed: bool => ensures allowed == codex_home_byte(*byte)))]
            |byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'_'),
        )
}

// Rule — An archive SHA-256 accepts either case of the hexadecimal alphabet.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures codex_skill_digest_rule(bytes, allowed)))]
pub fn codex_skill_digest(bytes: &[u8]) -> bool {
    bytes.len() == 64
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(allowed: bool => ensures allowed == codex_digest_byte(*byte)))]
            |byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte) || (b'A'..=b'F').contains(byte),
        )
}

// Rule — On Unix the launch cwd is exactly /home/cma/<workspace>/.worktrees/<name>.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures codex_worktree_shape_rule(parts, allowed)))]
pub fn codex_worktree_shape(parts: &[&str]) -> bool {
    parts.len() == 6
        && parts[0] == ""
        && parts[1] == "home"
        && parts[2] == "cma"
        && !parts[3].is_empty()
        && parts[3] != "."
        && parts[3] != ".."
        && parts[4] == ".worktrees"
        && !parts[5].is_empty()
        && parts[5] != "."
        && parts[5] != ".."
}
