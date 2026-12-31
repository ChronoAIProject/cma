verus! {

pub open spec fn socket_component_rule(name: Seq<u8>, result: bool) -> bool {
    result <==> (
        name.len() > 0
        && !((name.len() == 1 && name[0] == b'.') || (name.len() == 2 && name[0] == b'.' && name[1] == b'.'))
        && (forall |i: int| 0 <= i < name.len() ==> #[trigger] name[i] != 0 && name[i] != b'/')
    )
}

pub open spec fn socket_parent_rule(mode: u32, owner: u32, effective_owner: u32, result: bool) -> bool {
    result <==> mode & 0o170000 == 0o040000 && mode & 0o077 == 0 && owner == effective_owner
}

pub open spec fn socket_attempt_rule(attempted: u8, result: Option<u8>) -> bool {
    &&& (result is Some) <==> attempted < 8
    &&& result is Some ==> result->Some_0 as int == attempted as int + 1
}

pub open spec fn socket_scratch_create_rule(status: i32, errno: Option<i32>, result: ScratchCreate) -> bool {
    &&& status == 0 ==> result is Made
    &&& (status != 0 && errno == Some(17)) ==> result is Collision
    &&& (status != 0 && errno != Some(17)) ==> result is Failed
}

pub open spec fn socket_descriptor_rule(raw: i32, result: Option<i32>) -> bool {
    &&& (result is Some) <==> raw >= 0
    &&& result is Some ==> result->Some_0 == raw
}

pub open spec fn socket_cleanup_rule(removed: bool, result: bool) -> bool {
    !result == removed
}

pub open spec fn socket_unlink_rule(status: i32, errno: Option<i32>, result: bool) -> bool {
    !result <==> status != 0 && errno != Some(2)
}

pub open spec fn socket_status_rule(status: i32, result: bool) -> bool {
    !result <==> status != 0
}

pub open spec fn socket_fork_rule(raw: i32, result: ForkedSocket) -> bool {
    &&& (result is Failed) <==> raw < 0
    &&& (result is Child) <==> raw == 0
    &&& (result is Parent) <==> raw > 0
    &&& match result {
        ForkedSocket::Parent(pid) => pid == raw,
        _ => true,
    }
}

pub open spec fn socket_child_exit_rule(bound: i32, closed: i32, result: i32) -> bool {
    &&& (result == 0) <==> bound == 0 && closed == 0
    &&& (result == 1) <==> bound != 0 || closed != 0
}

pub open spec fn socket_wait_rule(child: i32, reaped: i32, status: i32, errno: Option<i32>, result: SocketWait) -> bool {
    let success = child == reaped && status & 0x7f == 0 && (status >> 8) & 0xff == 0;
    let interrupted = child != reaped && errno == Some(4);
    &&& success ==> result is Success
    &&& interrupted ==> result is Retry
    &&& (!success && !interrupted) ==> result is Failed
}

}
