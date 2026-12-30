#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("archive_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const GITHUB_PREFIX: &[u8; 19] = b"https://github.com/";

// Rule — Recognize the canonical repository locator and lowercase 40-digit commit; return the owner/name separator.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_locator_rule(repository@, commit@, result)))]
pub fn archive_separator(repository: &[u8], commit: &[u8]) -> Option<usize> {
    if repository.len() < GITHUB_PREFIX.len() || !valid_commit(commit) {
        return None;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        i <= GITHUB_PREFIX.len() <= repository.len(),
        valid_commit_rule(commit@),
        forall |j: int| 0 <= j < i ==> #[trigger] repository@[j] == GITHUB_PREFIX@[j],
        decreases GITHUB_PREFIX.len() - i
    ))]
    while i < GITHUB_PREFIX.len() {
        if repository[i] != GITHUB_PREFIX[i] {
            return None;
        }
        i += 1;
    }
    let mut separator = GITHUB_PREFIX.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        GITHUB_PREFIX.len() <= separator <= repository.len(),
        valid_commit_rule(commit@),
        forall |j: int| 0 <= j < GITHUB_PREFIX.len() ==> #[trigger] repository@[j] == GITHUB_PREFIX@[j],
        forall |j: int| GITHUB_PREFIX.len() <= j < separator ==> #[trigger] repository@[j] != b'/',
        decreases repository.len() - separator
    ))]
    while separator < repository.len() && repository[separator] != b'/' {
        separator += 1;
    }
    if separator == repository.len() {
        return None;
    }
    let owner = repository.get(GITHUB_PREFIX.len()..separator).unwrap();
    let name = repository.get(separator + 1..).unwrap();
    if valid_component(owner) && valid_component(name) {
        Some(separator)
    } else {
        None
    }
}

// Rule — Each component has 1–100 ASCII letters/digits/dots/underscores/hyphens, excluding dot and dot-dot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == archive_component_rule(part@)))]
pub fn valid_component(part: &[u8]) -> bool {
    if part.is_empty()
        || part.len() > 100
        || (part.len() == 1 && part[0] == b'.')
        || (part.len() == 2 && part[0] == b'.' && part[1] == b'.')
    {
        return false;
    }
    part.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == archive_component_byte(*byte)))]
        |byte| byte.is_ascii_alphanumeric() || matches!(*byte,b'.' | b'_' | b'-'),
    )
}

// Rule — The commit is exactly forty lowercase hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == valid_commit_rule(commit@)))]
pub fn valid_commit(commit: &[u8]) -> bool {
    commit.len() == 40 && commit.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == (48 <= *byte <= 57 || 97 <= *byte <= 102)))]
        |byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
    )
}
