verus! {

pub open spec fn desktop_leader_rule(
    pid: i32, supervisor: i32, process: (i32, i32, i32, u64), retained: Option<u64>,
) -> bool {
    &&& (retained is Some) <==> (process.0, process.1, process.2) == (supervisor, pid, pid)
    &&& retained matches Some(ticks) ==> ticks == process.3
}

pub open spec fn desktop_peer_rule(leader: i32, session: i32, ticks: u64, retained: Option<u64>) -> bool {
    &&& (retained is None) <==> session != leader
    &&& retained matches Some(observed) ==> observed == ticks
}

pub open spec fn desktop_process_state_rule(state: &str, live: bool) -> bool {
    let dead = set!["Z"@, "X"@, "x"@];
    live <==> !dead.contains(state@)
}

pub open spec fn desktop_process_stamp_rule(held: (i32, u64), observed: Option<u64>, retained: Option<(i32, u64)>) -> bool {
    &&& (retained is Some) <==> observed == Some(held.1)
    &&& retained matches Some(stamp) ==> stamp == held
}

pub open spec fn desktop_socket_rule(socket: bool, visible: (u64, u64), pinned: (u64, u64), current: bool) -> bool {
    current <==> socket && visible == pinned
}

pub open spec fn desktop_socket_peer_rule(expected: (i32, u64), observed: (i32, u64), current: bool) -> bool {
    current <==> expected == observed
}

pub open spec fn desktop_peer_pid_rule(credential: Option<i32>, peer: Option<i32>) -> bool {
    &&& (peer is Some) <==> (credential matches Some(pid) && pid >= 1)
    &&& peer matches Some(pid) ==> credential == Some(pid)
}

pub open spec fn desktop_guardian_event_rule(count: usize, observed: u8, expected: u8, confirmed: bool) -> bool {
    confirmed <==> (count, observed) == (1usize, expected)
}

pub open spec fn desktop_unreaped_rule(status: i32, signal: i32, error: Option<i32>, no_child: i32, exited: bool) -> bool {
    exited <==> ((status == 0 && signal != 0) || (status != 0 && error == Some(no_child)))
}

pub open spec fn desktop_supervision_flag_rule(raw: Option<&str>, enabled: Result<bool, ()>) -> bool {
    &&& (enabled matches Ok(value) && value) <==> (raw matches Some(text) && text@ == "true"@)
    &&& (enabled matches Ok(value) && !value) <==> (raw is None || (raw matches Some(text) && text@ == "false"@))
}

pub open spec fn desktop_managed_pid_rule(raw: u32, pid: Option<i32>) -> bool {
    &&& (pid is None) <==> raw > i32::MAX as u32
    &&& pid matches Some(selected) ==> selected as int == raw as int
}

pub open spec fn desktop_group_target_rule(pid: i32, target: Option<i32>) -> bool {
    &&& (target is None) <==> pid == i32::MIN
    &&& target matches Some(group) ==> group + pid == 0
}

pub open spec fn desktop_greeting_rule(banner: [u8; 12], valid: bool) -> bool {
    let digits = |i: int| 4 <= i <= 6 || 8 <= i <= 10;
    valid <==> (banner@[0] == b'R' && banner@[1] == b'F'
        && banner@[2] == b'B' && banner@[3] == b' '
        && banner@[7] == b'.' && banner@[11] == b'\n'
        && (forall|i: int| digits(i) ==> b'0' <= #[trigger] banner@[i] <= b'9'))
}

pub open spec fn desktop_start_mode_rule(launch_state: u8, closed: u8, guarded: bool, selected: Option<bool>) -> bool {
    &&& (selected is None) <==> launch_state == closed
    &&& selected matches Some(mode) ==> mode == guarded
}

pub open spec fn desktop_generation_active_rule(signal: Option<Result<bool, ()>>, active: bool) -> bool {
    !active <==> (signal matches Some(inner) && inner is Err)
}

}
