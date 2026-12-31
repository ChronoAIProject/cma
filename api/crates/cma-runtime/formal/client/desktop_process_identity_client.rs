use cma_runtime::desktop_process_identity::*;
use vstd::prelude::*;

verus! {

pub fn check_process_leader(pid: i32, parent: i32, stat: (i32, i32, i32, u64)) {
    let own = desktop_leader_identity(17, 3, (3, 17, 17, 99));
    let foreign_parent = desktop_leader_identity(17, 3, (4, 17, 17, 99));
    let foreign_group = desktop_leader_identity(17, 3, (3, 18, 17, 99));
    assert(own == Some(99) && foreign_parent is None && foreign_group is None); // checks desktop_leader_rule as process-leader with desktop_process_identity_client::check_process_leader in desktop_process_identity::desktop_leader_contract
    let selected = desktop_leader_identity(pid, parent, stat);
    assert(selected matches Some(ticks) ==> stat.0 == parent && stat.1 == pid && stat.2 == pid && ticks == stat.3);
}

pub fn check_process_peer(leader: i32, session: i32, ticks: u64) {
    let owned = desktop_peer_identity(17, 17, 99);
    let moved = desktop_peer_identity(17, 21, 99);
    assert(owned == Some(99) && moved is None); // checks desktop_peer_rule as process-peer with desktop_process_identity_client::check_process_peer in desktop_process_identity::desktop_peer_contract
    let selected = desktop_peer_identity(leader, session, ticks);
    assert(selected matches Some(actual) ==> leader == session && actual == ticks);
}

pub fn check_process_live_state(state: &str) {
    let sleeping = desktop_process_state_live("S");
    let zombie = desktop_process_state_live("Z");
    let dead = desktop_process_state_live("X");
    let old_dead_state = desktop_process_state_live("x");
    assert(sleeping && !zombie && !dead && !old_dead_state); // checks desktop_process_state_rule as process-live-state with desktop_process_identity_client::check_process_live_state in desktop_process_identity::desktop_state_contract
    let live = desktop_process_state_live(state);
    assert(live ==> state@ != "Z"@ && state@ != "x"@ && state@ != "X"@);
}

pub fn check_process_stamp(held: (i32, u64), observed: Option<u64>) {
    let own = desktop_process_stamp((17, 99), Some(99));
    let reused = desktop_process_stamp((17, 99), Some(100));
    let absent = desktop_process_stamp((17, 99), None);
    assert(own == Some((17i32, 99u64)) && reused is None && absent is None); // checks desktop_process_stamp_rule as process-stamp with desktop_process_identity_client::check_process_stamp in desktop_process_identity::desktop_stamp_contract
    let stamp = desktop_process_stamp(held, observed);
    assert(stamp matches Some(expected) ==> expected == held && observed == Some(expected.1));
}

pub fn check_process_socket(is_socket: bool, observed: (u64, u64), pinned: (u64, u64)) {
    let exact = desktop_socket_current(true, (3, 5), (3, 5));
    let moved = desktop_socket_current(true, (3, 6), (3, 5));
    let not_socket = desktop_socket_current(false, (3, 5), (3, 5));
    assert(exact && !moved && !not_socket); // checks desktop_socket_rule as process-socket with desktop_process_identity_client::check_process_socket in desktop_process_identity::desktop_socket_contract
    let current = desktop_socket_current(is_socket, observed, pinned);
    assert(current ==> is_socket && observed.0 == pinned.0 && observed.1 == pinned.1);
}

pub fn check_process_socket_peer(expected: (i32, u64), observed: (i32, u64)) {
    let exact = desktop_socket_peer((17, 99), (17, 99));
    let newer = desktop_socket_peer((17, 99), (17, 100));
    let another = desktop_socket_peer((17, 99), (18, 99));
    assert(exact && !newer && !another); // checks desktop_socket_peer_rule as process-socket-peer with desktop_process_identity_client::check_process_socket_peer in desktop_process_identity::desktop_socket_peer_contract
    let current = desktop_socket_peer(expected, observed);
    assert(current ==> expected.0 == observed.0 && expected.1 == observed.1);
}

pub fn check_process_peer_pid(credential: Option<i32>) {
    let absent = desktop_peer_pid(None);
    let zero = desktop_peer_pid(Some(0));
    let positive = desktop_peer_pid(Some(1));
    assert(absent is None && zero is None && positive == Some(1)); // checks desktop_peer_pid_rule as process-peer-pid with desktop_process_identity_client::check_process_peer_pid in desktop_process_identity::desktop_peer_pid_contract
    let peer = desktop_peer_pid(credential);
    assert(peer matches Some(pid) ==> pid >= 1 && credential == Some(pid));
}

pub fn check_process_guardian_event(count: usize, observed: u8, expected: u8) {
    let received = desktop_guardian_event(1, 2, 2);
    let missing = desktop_guardian_event(0, 2, 2);
    let different = desktop_guardian_event(1, 1, 2);
    assert(received && !missing && !different); // checks desktop_guardian_event_rule as process-guardian-event with desktop_process_identity_client::check_process_guardian_event in desktop_process_identity::desktop_guardian_event_contract
    let event = desktop_guardian_event(count, observed, expected);
    assert(event ==> count == 1 && observed == expected);
}

pub fn check_process_exit(status: i32, signal: i32, errno: Option<i32>, no_child: i32) {
    let later = desktop_exit_observed(0, 0, None, 10);
    let signaled = desktop_exit_observed(0, 17, None, 10);
    let reaped = desktop_exit_observed(-1, 0, Some(10), 10);
    let interrupted = desktop_exit_observed(-1, 0, Some(4), 10);
    assert(!later && signaled && reaped && !interrupted); // checks desktop_unreaped_rule as process-exit with desktop_process_identity_client::check_process_exit in desktop_process_identity::desktop_exit_contract
    let exited = desktop_exit_observed(status, signal, errno, no_child);
    assert(exited && status != 0 ==> errno == Some(no_child));
    assert(exited && status == 0 ==> signal != 0);
}

pub fn check_process_flag(setting: Option<&str>) {
    let absent = desktop_supervision_flag(None);
    let enabled = desktop_supervision_flag(Some("true"));
    let invalid = desktop_supervision_flag(Some("TRUE"));
    proof {
        reveal_strlit("TRUE");
        reveal_strlit("true");
        reveal_strlit("false");
        assert("TRUE"@.len() == 4 && "false"@.len() == 5);
        assert("TRUE"@[0] == 'T' && "true"@[0] == 't');
    }
    assert((absent matches Ok(value) && !value) && (enabled matches Ok(value) && value) && invalid is Err); // checks desktop_supervision_flag_rule as process-supervision-flag with desktop_process_identity_client::check_process_flag in desktop_process_identity::desktop_flag_contract
    let parsed = desktop_supervision_flag(setting);
    assert(parsed matches Ok(value) && value ==> (setting matches Some(text) && text@ == "true"@));
}

pub fn check_process_managed_pid(raw: u32) {
    let valid = desktop_managed_pid(17);
    let boundary = desktop_managed_pid(2147483647);
    let overflow = desktop_managed_pid(2147483648);
    assert(valid == Some(17) && boundary == Some(2147483647) && overflow is None); // checks desktop_managed_pid_rule as process-managed-pid with desktop_process_identity_client::check_process_managed_pid in desktop_process_identity::desktop_managed_pid_contract
    let selected = desktop_managed_pid(raw);
    assert(selected matches Some(pid) ==> pid >= 0 && pid as int == raw as int);
}

pub fn check_process_group_target(pid: i32) {
    let group = desktop_group_target(17);
    let overflow = desktop_group_target(i32::MIN);
    assert(group == Some(-17i32) && overflow is None); // checks desktop_group_target_rule as process-group-target with desktop_process_identity_client::check_process_group_target in desktop_process_identity::desktop_group_target_contract
    let target = desktop_group_target(pid);
    assert(target matches Some(group) ==> group + pid == 0);
}

pub fn check_process_greeting(banner: [u8; 12]) {
    let accepted = [b'R', b'F', b'B', b' ', b'0', b'0', b'3', b'.', b'0', b'0', b'8', b'\n'];
    let refused = [b'R', b'F', b'B', b' ', b'0', b'0', b'x', b'.', b'0', b'0', b'8', b'\n'];
    assert forall|i: int| (4 <= i <= 6 || 8 <= i <= 10)
        implies b'0' <= #[trigger] accepted@[i] <= b'9' by {
        assert(i == 4 || i == 5 || i == 6 || i == 8 || i == 9 || i == 10);
    }
    assert(refused@[6] == b'x');
    let valid = desktop_greeting_valid(accepted);
    let invalid = desktop_greeting_valid(refused);
    assert(valid && !invalid); // checks desktop_greeting_rule as process-greeting with desktop_process_identity_client::check_process_greeting in desktop_process_identity::desktop_greeting_contract
    let valid = desktop_greeting_valid(banner);
    assert(valid ==> banner@[0] == b'R' && banner@[7] == b'.' && b'0' <= banner@[10] <= b'9');
}

pub fn check_process_start_mode(state: u8, closed: u8, guarded: bool) {
    let stopped = desktop_start_mode(2, 2, true);
    let protected = desktop_start_mode(0, 2, true);
    let legacy = desktop_start_mode(0, 2, false);
    assert(stopped is None && protected == Some(true) && legacy == Some(false)); // checks desktop_start_mode_rule as process-start-mode with desktop_process_identity_client::check_process_start_mode in desktop_process_identity::desktop_start_contract
    let selected = desktop_start_mode(state, closed, guarded);
    assert(selected is Some ==> state != closed);
}

pub fn check_process_generation(signal: Option<Result<bool, ()>>) {
    let legacy = desktop_generation_active(None);
    let current = desktop_generation_active(Some(Ok(false)));
    let invalidated = desktop_generation_active(Some(Err(())));
    assert(legacy && current && !invalidated); // checks desktop_generation_active_rule as process-generation with desktop_process_identity_client::check_process_generation in desktop_process_identity::desktop_generation_contract
    let active = desktop_generation_active(signal);
    assert(signal matches Some(inner) && inner is Err ==> !active);
}

}
