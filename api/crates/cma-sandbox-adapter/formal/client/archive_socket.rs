use cma_sandbox_adapter::archive_socket_policy::*;
use vstd::prelude::*;

verus! {

pub fn check_component(name: &[u8]) {
    let accepted = socket_component_allowed(name);
    let ghost separator = exists |i: int| 0 <= i < name@.len()
        && (#[trigger] name@[i] == b'/' || name@[i] == 0);
    let ghost reserved = name@ == seq![b'.'] || name@ == seq![b'.', b'.'];
    let ordinary = socket_component_allowed(&[b'.', 0xff]);
    let parent = socket_component_allowed(&[b'.', b'.']);
    let slash = socket_component_allowed(&[b'a', b'/', b'b']);
    let nul = socket_component_allowed(&[b'a', 0, b'b']);
    assert(accepted == (!separator && !reserved && name@.len() != 0) && ordinary && !parent && !slash && !nul) by { // checks socket_component_rule with archive_socket::check_component in archive_socket_policy_boundaries
        if name@.len() == 1 && name@[0] == b'.' {
            assert(name@ =~= seq![b'.']);
        }
        if name@.len() == 2 && name@[0] == b'.' && name@[1] == b'.' {
            assert(name@ =~= seq![b'.', b'.']);
        }
    }
}

pub fn check_parent(mode: u32, owner: u32, effective_owner: u32) {
    let candidate = socket_parent_is_private(mode, owner, effective_owner);
    let private = socket_parent_is_private(0o040700, 17, 17);
    let public = socket_parent_is_private(0o040701, 17, 17);
    let foreign = socket_parent_is_private(0o040700, 17, 18);
    let regular = socket_parent_is_private(0o100700, 17, 17);
    proof {
        assert(0o040700u32 & 0o170000 == 0o040000 && 0o040700u32 & 0o077 == 0) by (bit_vector);
        assert(0o040701u32 & 0o077 != 0) by (bit_vector);
        assert(0o100700u32 & 0o170000 != 0o040000) by (bit_vector);
    }
    assert((candidate ==> mode & 0o077 == 0 && owner == effective_owner) && private && !public && !foreign && !regular); // checks socket_parent_rule with archive_socket::check_parent in archive_socket_policy_boundaries
}

pub fn check_scratch_attempt(attempted: u8) {
    let next = socket_next_scratch_attempt(attempted);
    let first = socket_next_scratch_attempt(0);
    let last = socket_next_scratch_attempt(7);
    let capped = socket_next_scratch_attempt(8);
    let high = socket_next_scratch_attempt(u8::MAX);
    assert((next is Some ==> attempted < 8 && next->Some_0 as int == attempted as int + 1) && first == Some(1) && last == Some(8) && capped is None && high is None); // checks socket_attempt_rule with archive_socket::check_scratch_attempt in archive_socket_policy_boundaries
}

pub fn check_scratch_create(status: i32, errno: Option<i32>) {
    let actual = socket_scratch_creation(status, errno);
    let made = socket_scratch_creation(0, Some(17));
    let collision = socket_scratch_creation(-1, Some(17));
    let denied = socket_scratch_creation(-1, Some(13));
    let unknown = socket_scratch_creation(-1, None);
    assert((actual is Collision ==> status != 0 && errno == Some(17)) && made is Made && collision is Collision && denied is Failed && unknown is Failed); // checks socket_scratch_create_rule with archive_socket::check_scratch_create in archive_socket_policy_boundaries
}

pub fn check_descriptor(raw: i32) {
    let actual = socket_descriptor(raw);
    let standard = socket_descriptor(0);
    let owned = socket_descriptor(17);
    let bad = socket_descriptor(-1);
    assert((actual is Some ==> raw >= 0 && actual->Some_0 == raw) && standard == Some(0) && owned == Some(17) && bad is None); // checks socket_descriptor_rule with archive_socket::check_descriptor in archive_socket_policy_boundaries
}

pub fn check_cleanup() {
    let pending = socket_cleanup_needed(false);
    let removed = socket_cleanup_needed(true);
    assert(pending && !removed); // checks socket_cleanup_rule with archive_socket::check_cleanup in archive_socket_policy_boundaries
}

pub fn check_unlink(status: i32, errno: Option<i32>) {
    let actual = socket_scratch_unlinked(status, errno);
    let removed = socket_scratch_unlinked(0, Some(13));
    let already_absent = socket_scratch_unlinked(-1, Some(2));
    let denied = socket_scratch_unlinked(-1, Some(13));
    assert((actual && status != 0 ==> errno == Some(2)) && removed && already_absent && !denied); // checks socket_unlink_rule with archive_socket::check_unlink in archive_socket_policy_boundaries
}

pub fn check_status() {
    let successful = socket_call_succeeded(0);
    let failed = socket_call_succeeded(-1);
    let nonzero = socket_call_succeeded(1);
    assert(successful && !failed && !nonzero); // checks socket_status_rule with archive_socket::check_status in archive_socket_policy_boundaries
}

pub fn check_fork(raw: i32) {
    let actual = socket_fork_branch(raw);
    let failed = socket_fork_branch(-1);
    let child = socket_fork_branch(0);
    let parent = socket_fork_branch(17);
    let ghost actual_has_exact_pid = match actual {
        ForkedSocket::Parent(pid) => raw == pid && pid > 0,
        _ => true,
    };
    let ghost concrete_pid_preserved = match parent {
        ForkedSocket::Parent(17) => true,
        _ => false,
    };
    assert(actual_has_exact_pid && failed is Failed && child is Child && concrete_pid_preserved); // checks socket_fork_rule with archive_socket::check_fork in archive_socket_policy_boundaries
}

pub fn check_child_status(bound: i32, closed: i32) {
    let result = socket_child_exit_status(bound, closed);
    let successful = socket_child_exit_status(0, 0);
    let bind_failed = socket_child_exit_status(-1, 0);
    let close_failed = socket_child_exit_status(0, -1);
    assert((result != 0 ==> result == 1 && (bound != 0 || closed != 0)) && successful == 0 && bind_failed == 1 && close_failed == 1); // checks socket_child_exit_rule with archive_socket::check_child_status in archive_socket_policy_boundaries
}

pub fn check_wait(child: i32, reaped: i32, status: i32, errno: Option<i32>) {
    let actual = socket_wait_result(child, reaped, status, errno);
    let success = socket_wait_result(17, 17, 0, Some(4));
    let killed = socket_wait_result(17, 17, 9, Some(4));
    let child_refused = socket_wait_result(17, 17, 256, None);
    let foreign = socket_wait_result(17, 18, 0, None);
    let unavailable = socket_wait_result(17, -1, 0, Some(10));
    let interrupted = socket_wait_result(17, -1, 0, Some(4));
    proof {
        assert(0i32 & 0x7f == 0 && (0i32 >> 8) & 0xff == 0) by (bit_vector);
        assert(9i32 & 0x7f != 0 && (256i32 >> 8) & 0xff != 0) by (bit_vector);
    }
    assert((actual is Success ==> child == reaped) && (actual is Retry ==> child != reaped && errno == Some(4)) && success is Success && killed is Failed && child_refused is Failed && foreign is Failed && unavailable is Failed && interrupted is Retry); // checks socket_wait_rule with archive_socket::check_wait in archive_socket_policy_boundaries
}

}
