use crate::worktree::SANDBOX_HOME;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("worktree_recovery_identity_spec.rs");

/// Match the retained AddWorktree identity before computing the original request digest.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    requires worktree_add_digest_available(stored, workspace, worktree, digest),
    ensures worktree_add_receipt_rule(stored, workspace, worktree, expected, digest, matches),
))]
pub fn worktree_add_identity_matches(
    stored: &str,
    workspace: &str,
    worktree: &str,
    expected: &str,
    digest: impl FnOnce() -> String,
) -> bool {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("worktree:");
        reveal_strlit(":");
        reveal_strlit(":add:v1");
    }
    let mut operation = "worktree:".to_owned();
    operation.push_str(workspace);
    operation.push(':');
    operation.push_str(worktree);
    operation.push_str(":add:v1");
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(operation@ =~= worktree_add_operation_text(workspace@, worktree@));
    }
    if stored != operation.as_str() {
        return false;
    }
    let computed = digest();
    let matches = expected == computed.as_str();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(digest.ensures((), computed));
    }
    matches
}

/// Borrow the nonempty workspace component of the recorded checkout path.
#[cfg_attr(verus_keep_ghost, verus_spec(workspace =>
    ensures recorded_worktree_workspace_rule(path, worktree, workspace),
))]
pub fn recorded_worktree_workspace<'a>(path: &'a [u8], worktree: &[u8]) -> Option<&'a [u8]> {
    let home = SANDBOX_HOME.as_bytes();
    let separator = "/.worktrees/".as_bytes();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("/home/cma/");
        vstd::string::is_ascii_spec_bytes(SANDBOX_HOME);
        assert(home@ =~= recorded_worktree_home());
        reveal_strlit("/.worktrees/");
        vstd::string::is_ascii_spec_bytes("/.worktrees/");
        assert(separator@ =~= recorded_worktree_separator());
    }
    if !path.starts_with(home) {
        return None;
    }
    let checkout = &path[home.len()..path.len()];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let end = path@.len() as int - worktree@.len() as int;
        assert(checkout@ =~= path@.skip(home.len() as int));
        if end >= home@.len() {
            assert(checkout@.skip(end - home@.len() as int) =~= path@.skip(end));
        }
    }
    if !checkout.ends_with(worktree) {
        return None;
    }
    let parent = &checkout[0..checkout.len() - worktree.len()];
    if parent.len() <= separator.len() || !parent.ends_with(separator) {
        return None;
    }
    let workspace = &parent[0..parent.len() - separator.len()];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let end = path@.len() as int - worktree@.len() as int;
        let start = end - separator@.len() as int;
        assert(parent@ =~= path@.subrange(home@.len() as int, end));
        assert(path@.subrange(start, end) =~= parent@.skip(parent@.len() as int - separator@.len() as int));
        assert(workspace@ =~= path@.subrange(home@.len() as int, start));
        assert(path@.subrange(start, end) =~= separator@);
        assert(path@.skip(end) =~= worktree@);
        assert(path@.take(home@.len() as int) =~= home@);
    }
    Some(workspace)
}

/// Encode the UTF-8 byte length as a saturated four-byte big-endian value.
#[cfg_attr(verus_keep_ghost, verus_spec(bytes => ensures worktree_digest_length_rule(length, bytes)))]
pub fn worktree_digest_length(length: usize) -> [u8; 4] {
    let n = if length > u32::MAX as usize { u32::MAX } else { length as u32 };
    let (b3, n) = ((n % 256) as u8, n / 256);
    let (b2, n) = ((n % 256) as u8, n / 256);
    let (b1, n) = ((n % 256) as u8, n / 256);
    [n as u8, b1, b2, b3]
}

/// The request digest starts with its domain tag, then the three original framed fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worktree_digest_inputs_rule(workspace, worktree, base, result)))]
pub fn worktree_add_digest_inputs<'a>(
    workspace: &'a str,
    worktree: &'a str,
    base: &'a str,
) -> (&'static [u8], [([u8; 4], &'a [u8]); 3]) {
    let workspace = workspace.as_bytes();
    let worktree = worktree.as_bytes();
    let base = base.as_bytes();
    let workspace_frame = (worktree_digest_length(workspace.len()), workspace);
    let worktree_frame = (worktree_digest_length(worktree.len()), worktree);
    let base_frame = (worktree_digest_length(base.len()), base);
    let tag = "chrono.worktree.add.v1\0".as_bytes();
    (tag, [workspace_frame, worktree_frame, base_frame])
}
