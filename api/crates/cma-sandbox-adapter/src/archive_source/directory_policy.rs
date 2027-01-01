#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("directory_policy_spec.rs");

// Rule — A null readdir result completes the scan only with an observed zero errno.
#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures archive_directory_end_rule(errno, complete)))]
pub fn archive_directory_end(errno: Option<i32>) -> bool {
    matches!(errno, Some(0))
}

// Rule — Exclude the exact current-directory and parent-directory entries.
#[cfg_attr(verus_keep_ghost, verus_spec(child => ensures archive_directory_child_rule(name@, child)))]
pub fn archive_directory_child(name: &[u8]) -> bool {
    let current = name.len() == 1 && name[0] == b'.';
    let parent = name.len() == 2 && name[0] == b'.' && name[1] == b'.';
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(current == (name@ =~= seq![b'.']));
        assert(parent == (name@ =~= seq![b'.', b'.']));
    }
    !current && !parent
}

// libc 0.2.190 src/unix/{bsd/apple/mod.rs,linux_like/linux_l4re_shared.rs} defines EEXIST.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ARCHIVE_EXISTS_ERRNO: i32 = 17;
// Rule — An exclusive create may reconcile or retry only a native EEXIST.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures archive_existing_path_rule(errno, found)))]
pub fn archive_existing_path(errno: Option<i32>) -> bool {
    errno == Some(ARCHIVE_EXISTS_ERRNO)
}
