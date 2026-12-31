use cma_runtime::desktop_process_identity::*;

#[test]
fn desktop_leader_contract() {
    assert_eq!(desktop_leader_identity(17, 3, (3, 17, 17, 99)), Some(99));
    for stat in [(4, 17, 17, 99), (3, 18, 17, 99), (3, 17, 18, 99)] {
        assert_eq!(desktop_leader_identity(17, 3, stat), None);
    }
}

#[test]
fn desktop_peer_contract() {
    assert_eq!(desktop_peer_identity(17, 17, u64::MAX), Some(u64::MAX));
    assert_eq!(desktop_peer_identity(17, 21, 99), None);
}

#[test]
fn desktop_state_contract() {
    assert!(desktop_process_state_live("S"));
    assert!(desktop_process_state_live("R"));
    for state in ["Z", "X", "x"] {
        assert!(!desktop_process_state_live(state));
    }
}

#[test]
fn desktop_stamp_contract() {
    assert_eq!(desktop_process_stamp((17, 99), Some(99)), Some((17, 99)));
    assert_eq!(desktop_process_stamp((17, 99), Some(100)), None);
    assert_eq!(desktop_process_stamp((17, 99), None), None);
}

#[test]
fn desktop_socket_contract() {
    assert!(desktop_socket_current(true, (3, 5), (3, 5)));
    assert!(!desktop_socket_current(true, (3, 6), (3, 5)));
    assert!(!desktop_socket_current(true, (4, 5), (3, 5)));
    assert!(!desktop_socket_current(false, (3, 5), (3, 5)));
}

#[test]
fn desktop_socket_peer_contract() {
    assert!(desktop_socket_peer((17, 99), (17, 99)));
    assert!(!desktop_socket_peer((17, 99), (18, 99)));
    assert!(!desktop_socket_peer((17, 99), (17, 100)));
}

#[test]
fn desktop_peer_pid_contract() {
    assert_eq!(desktop_peer_pid(None), None);
    assert_eq!(desktop_peer_pid(Some(0)), None);
    assert_eq!(desktop_peer_pid(Some(-1)), None);
    assert_eq!(desktop_peer_pid(Some(1)), Some(1));
}

#[test]
fn desktop_guardian_event_contract() {
    assert!(desktop_guardian_event(1, 2, 2));
    assert!(!desktop_guardian_event(0, 2, 2));
    assert!(!desktop_guardian_event(2, 2, 2));
    assert!(!desktop_guardian_event(1, 1, 2));
}

#[test]
fn desktop_exit_contract() {
    assert!(!desktop_exit_observed(0, 0, None, 10));
    assert!(desktop_exit_observed(0, 17, None, 10));
    assert!(desktop_exit_observed(-1, 0, Some(10), 10));
    assert!(!desktop_exit_observed(-1, 0, Some(4), 10));
    assert!(!desktop_exit_observed(-1, 17, None, 10));
}

#[test]
fn desktop_flag_contract() {
    assert_eq!(desktop_supervision_flag(None), Ok(false));
    assert_eq!(desktop_supervision_flag(Some("true")), Ok(true));
    assert_eq!(desktop_supervision_flag(Some("false")), Ok(false));
    for unknown in ["TRUE", "1", "0", " true", ""] {
        assert_eq!(desktop_supervision_flag(Some(unknown)), Err(()));
    }
}

#[test]
fn desktop_managed_pid_contract() {
    assert_eq!(desktop_managed_pid(0), Some(0));
    assert_eq!(desktop_managed_pid(2_147_483_647), Some(2_147_483_647));
    assert_eq!(desktop_managed_pid(2_147_483_648), None);
}

#[test]
fn desktop_group_target_contract() {
    assert_eq!(desktop_group_target(17), Some(-17));
    assert_eq!(desktop_group_target(0), Some(0));
    assert_eq!(desktop_group_target(i32::MIN), None);
}

#[test]
fn desktop_greeting_contract() {
    assert!(desktop_greeting_valid(*b"RFB 003.008\n"));
    assert!(desktop_greeting_valid(*b"RFB 000.999\n"));
    assert!(!desktop_greeting_valid(*b"RFB 00x.008\n"));
    assert!(!desktop_greeting_valid(*b"RFB 003,008\n"));
    assert!(!desktop_greeting_valid(*b"RFB 003.008\r"));
    assert!(!desktop_greeting_valid(*b"XFB 003.008\n"));
}

#[test]
fn desktop_start_contract() {
    assert_eq!(desktop_start_mode(2, 2, true), None);
    assert_eq!(desktop_start_mode(2, 2, false), None);
    assert_eq!(desktop_start_mode(0, 2, false), Some(false));
    assert_eq!(desktop_start_mode(1, 2, true), Some(true));
}

#[test]
fn desktop_generation_contract() {
    assert!(desktop_generation_active(None));
    assert!(desktop_generation_active(Some(Ok(false))));
    assert!(desktop_generation_active(Some(Ok(true))));
    assert!(!desktop_generation_active(Some(Err(()))));
}
