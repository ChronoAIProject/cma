//! Eligibility and syscall-result decisions for descriptor-relative socket restore.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("socket_policy_spec.rs");

// POSIX specifies the permission and file-type masks. The Unix targets agree on these errno values.
// https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/sys_stat.h.html
// libc 0.2.190 src/unix/{bsd/mod.rs,linux_like/linux_l4re_shared.rs}: ENOENT, EINTR and EEXIST.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const MISSING: i32 = 2;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const INTERRUPTED: i32 = 4;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const EXISTS: i32 = 17;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures socket_component_rule(name@, result)))]
pub fn socket_component_allowed(name: &[u8]) -> bool {
    if name.is_empty() {
        return false;
    }
    if name[0] == b'.' && (name.len() == 1 || (name.len() == 2 && name[1] == b'.')) {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant forall |i: int| 0 <= i < index ==> #[trigger] name@[i] != 0 && name@[i] != b'/',
    ))]
    for index in 0..name.len() {
        if name[index] == b'/' || name[index] == 0 {
            return false;
        }
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures socket_parent_rule(mode, owner, effective_owner, result)))]
pub fn socket_parent_is_private(mode: u32, owner: u32, effective_owner: u32) -> bool {
    mode & 0o170000 == 0o040000 && mode & 0o077 == 0 && owner == effective_owner
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures socket_attempt_rule(attempted, result)))]
pub fn socket_next_scratch_attempt(attempted: u8) -> Option<u8> {
    if attempted < 8 {
        Some(attempted + 1)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ScratchCreate {
    Made,
    Collision,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures socket_scratch_create_rule(status, errno, result)))]
pub fn socket_scratch_creation(status: i32, errno: Option<i32>) -> ScratchCreate {
    if status == 0 {
        ScratchCreate::Made
    } else if errno == Some(EXISTS) {
        ScratchCreate::Collision
    } else {
        ScratchCreate::Failed
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures socket_descriptor_rule(raw, result)))]
pub fn socket_descriptor(raw: i32) -> Option<i32> {
    if raw >= 0 {
        Some(raw)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures socket_cleanup_rule(removed, result)))]
pub fn socket_cleanup_needed(removed: bool) -> bool {
    !removed
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures socket_unlink_rule(status, errno, result)))]
pub fn socket_scratch_unlinked(status: i32, errno: Option<i32>) -> bool {
    status == 0 || errno == Some(MISSING)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures socket_status_rule(status, result)))]
pub fn socket_call_succeeded(status: i32) -> bool {
    status == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ForkedSocket {
    Failed,
    Child,
    Parent(i32),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures socket_fork_rule(raw, result)))]
pub fn socket_fork_branch(raw: i32) -> ForkedSocket {
    if raw < 0 {
        ForkedSocket::Failed
    } else if raw == 0 {
        ForkedSocket::Child
    } else {
        ForkedSocket::Parent(raw)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures socket_child_exit_rule(bound, closed, result)))]
pub fn socket_child_exit_status(bound: i32, closed: i32) -> i32 {
    if bound == 0 && closed == 0 {
        0
    } else {
        1
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SocketWait {
    Success,
    Retry,
    Failed,
}

// libc 0.2.190 src/unix/{bsd,linux_like}/mod.rs defines WIFEXITED and WEXITSTATUS on these bits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures socket_wait_rule(child, reaped, status, errno, result)))]
pub fn socket_wait_result(child: i32, reaped: i32, status: i32, errno: Option<i32>) -> SocketWait {
    if child == reaped {
        if status & 0x7f == 0 && (status >> 8) & 0xff == 0 {
            SocketWait::Success
        } else {
            SocketWait::Failed
        }
    } else if errno == Some(INTERRUPTED) {
        SocketWait::Retry
    } else {
        SocketWait::Failed
    }
}
