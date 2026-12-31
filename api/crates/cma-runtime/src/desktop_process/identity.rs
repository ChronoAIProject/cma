//! Desktop process and listener identity checked against kernel observations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("identity_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(retained => ensures desktop_leader_rule(pid, supervisor, process, retained)))]
pub fn desktop_leader_identity(
    pid: i32,
    supervisor: i32,
    process: (i32, i32, i32, u64),
) -> Option<u64> {
    let (parent, group, session, ticks) = process;
    if parent == supervisor && group == pid && session == pid {
        Some(ticks)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(retained => ensures desktop_peer_rule(leader, session, ticks, retained)))]
pub fn desktop_peer_identity(leader: i32, session: i32, ticks: u64) -> Option<u64> {
    if session == leader {
        Some(ticks)
    } else {
        None
    }
}

/// Linux proc_pid_stat(5) describes Z, X and x as dead process states.
#[cfg_attr(verus_keep_ghost, verus_spec(live => ensures desktop_process_state_rule(state, live)))]
pub fn desktop_process_state_live(state: &str) -> bool {
    state != "Z" && state != "X" && state != "x"
}

#[cfg_attr(verus_keep_ghost, verus_spec(retained => ensures desktop_process_stamp_rule(held, observed, retained)))]
pub fn desktop_process_stamp(held: (i32, u64), observed: Option<u64>) -> Option<(i32, u64)> {
    match observed {
        Some(ticks) if held.1 == ticks => Some(held),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures desktop_socket_rule(socket, visible, pinned, current)))]
pub fn desktop_socket_current(socket: bool, visible: (u64, u64), pinned: (u64, u64)) -> bool {
    socket && visible.0 == pinned.0 && visible.1 == pinned.1
}

#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures desktop_socket_peer_rule(expected, observed, current)))]
pub fn desktop_socket_peer(expected: (i32, u64), observed: (i32, u64)) -> bool {
    expected.0 == observed.0 && expected.1 == observed.1
}

#[cfg_attr(verus_keep_ghost, verus_spec(peer => ensures desktop_peer_pid_rule(credential, peer)))]
pub fn desktop_peer_pid(credential: Option<i32>) -> Option<i32> {
    match credential {
        Some(pid) if pid > 0 => Some(pid),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures desktop_guardian_event_rule(count, observed, expected, confirmed)))]
pub fn desktop_guardian_event(count: usize, observed: u8, expected: u8) -> bool {
    count == 1 && observed == expected
}

#[cfg_attr(verus_keep_ghost, verus_spec(exited => ensures desktop_unreaped_rule(status, signal, error, no_child, exited)))]
pub fn desktop_exit_observed(status: i32, signal: i32, error: Option<i32>, no_child: i32) -> bool {
    if status == 0 {
        signal != 0
    } else {
        error == Some(no_child)
    }
}

#[allow(clippy::result_unit_err)]
#[cfg_attr(verus_keep_ghost, verus_spec(enabled => ensures desktop_supervision_flag_rule(raw, enabled)))]
pub fn desktop_supervision_flag(raw: Option<&str>) -> Result<bool, ()> {
    match raw {
        None => Ok(false),
        Some(value) if value == "false" => Ok(false),
        Some(value) if value == "true" => Ok(true),
        _ => Err(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(pid => ensures desktop_managed_pid_rule(raw, pid)))]
pub fn desktop_managed_pid(raw: u32) -> Option<i32> {
    if raw <= i32::MAX as u32 {
        Some(raw as i32)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(target => ensures desktop_group_target_rule(pid, target)))]
pub fn desktop_group_target(pid: i32) -> Option<i32> {
    pid.checked_neg()
}

/// The RFB version greeting has two decimal triples and an exact delimiter.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures desktop_greeting_rule(banner, valid)))]
pub fn desktop_greeting_valid(banner: [u8; 12]) -> bool {
    let valid = banner[0] == b'R'
        && banner[1] == b'F'
        && banner[2] == b'B'
        && banner[3] == b' '
        && banner[7] == b'.'
        && banner[11] == b'\n'
        && b'0' <= banner[4]
        && banner[4] <= b'9'
        && b'0' <= banner[5]
        && banner[5] <= b'9'
        && b'0' <= banner[6]
        && banner[6] <= b'9'
        && b'0' <= banner[8]
        && banner[8] <= b'9'
        && b'0' <= banner[9]
        && banner[9] <= b'9'
        && b'0' <= banner[10]
        && banner[10] <= b'9';
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall|i: int| (valid && (4 <= i <= 6 || 8 <= i <= 10))
            implies b'0' <= #[trigger] banner@[i] <= b'9' by {
            assert(i == 4 || i == 5 || i == 6 || i == 8 || i == 9 || i == 10);
        }
        if !valid {
            assert(banner@[4] == banner@[4] && banner@[5] == banner@[5] && banner@[6] == banner@[6]);
            assert(banner@[8] == banner@[8] && banner@[9] == banner@[9] && banner@[10] == banner@[10]);
        }
    }
    valid
}

#[cfg_attr(verus_keep_ghost, verus_spec(watched => ensures desktop_start_mode_rule(launch_state, closed, guarded, watched)))]
pub fn desktop_start_mode(launch_state: u8, closed: u8, guarded: bool) -> Option<bool> {
    if launch_state == closed {
        None
    } else {
        Some(guarded)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(active => ensures desktop_generation_active_rule(signal, active)))]
pub fn desktop_generation_active(signal: Option<Result<bool, ()>>) -> bool {
    match signal {
        Some(Err(())) => false,
        _ => true,
    }
}
