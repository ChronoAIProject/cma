use cma_runtime::slot_custody_plan::*;

#[test]
fn custodian_exit_contract() {
    let empty = custodian_exit(Some(0), None, 15, 10);
    let unclosed = custodian_exit(Some(70), Some(15), 15, 10);
    let stopped = custodian_exit(None, Some(10), 15, 10);
    let lost = custodian_exit(Some(149), None, 15, 10);
    let failed_start = custodian_exit(Some(150), None, 15, 10);
    assert!(
        empty == CustodianExit::Closed
            && unclosed == CustodianExit::NotEmptied
            && stopped == CustodianExit::Closed
            && lost == CustodianExit::CustodyLost
            && failed_start == CustodianExit::Closed
    );
}

#[test]
fn custodian_not_started_contract() {
    let absent = custodian_not_started(Some(149));
    let unknown = custodian_not_started(Some(150));
    let explicit = custodian_not_started(Some(152));
    assert!(absent.is_none() && unknown == Some(0i32) && explicit == Some(2i32));
}

#[test]
fn custodian_failure_status_contract() {
    let low = custodian_failure_status(Some(1));
    let high = custodian_failure_status(Some(105));
    let large = custodian_failure_status(Some(106));
    let missing = custodian_failure_status(None);
    assert!(low == 151 && high == 255 && large == 150 && missing == 150);
}

#[test]
fn custodian_program_contract() {
    let pinned = custodian_program::<u64, u64>(Ok(7), 2);
    let missing = custodian_program::<u64, u64>(Err((2, 9)), 2);
    let refused = custodian_program::<u64, u64>(Err((13, 9)), 2);
    assert!(
        pinned == CustodianProgram::Resolved(7u64)
            && missing == CustodianProgram::CurrentExecutable
            && refused == CustodianProgram::Refuse(9u64)
    );
}

#[test]
fn custodian_pidfd_gone_contract() {
    let missing = custodian_pidfd_gone(Some(3), 3);
    let refused = custodian_pidfd_gone(Some(9), 3);
    assert!(missing && !refused);
}

#[test]
fn custodian_zero_status_contract() {
    let success = custodian_zero_status(0);
    let refused = custodian_zero_status(-1);
    let other = custodian_zero_status(1);
    assert!(success && !refused && !other);
}

#[test]
fn custodian_signal_flags_contract() {
    let immediate = custodian_signal_flags(10, 10, 17);
    let child = custodian_signal_flags(17, 10, 17);
    let term = custodian_signal_flags(15, 10, 17);
    assert!(
        immediate.end_grace
            && immediate.close
            && !child.end_grace
            && !child.close
            && !term.end_grace
            && term.close
    );
}

#[test]
fn custodian_signal_wake_contract() {
    let ready = custodian_signal_wake(0);
    let absent = custodian_signal_wake(-1);
    assert!(ready == Some((0i32, 1u8)) && absent.is_none());
}

#[test]
fn custodian_signal_handlers_contract() {
    let rules = custodian_signal_handlers(17, 15, 10, 8, 4);
    assert!(rules == [(17, 12), (15, 8), (10, 8)]);
}

#[test]
fn custodian_subreaper_contract() {
    let enabled = custodian_subreaper(0, 1);
    let absent = custodian_subreaper(0, 0);
    let refused = custodian_subreaper(-1, 1);
    assert!(enabled && !absent && !refused);
}

#[test]
fn custodian_wait_contract() {
    let retained = custodian_wait::<u64>(Ok((false, false)));
    let exited = custodian_wait::<u64>(Ok((true, false)));
    let empty = custodian_wait::<u64>(Ok((false, true)));
    let refused = custodian_wait(Err(7u64));
    assert!(retained && !exited && !empty && !refused);
}

#[test]
fn custodian_poll_timeout_contract() {
    let zero = custodian_poll_timeout(0);
    let ordinary = custodian_poll_timeout(7);
    let too_large = custodian_poll_timeout(2147483648);
    assert!(zero == 1 && ordinary == 7 && too_large == 2147483647);
}

#[test]
fn custodian_reap_contract() {
    let watched = custodian_reap(7, 7, false, None, 10, 4);
    let foreign = custodian_reap(8, 7, false, None, 10, 4);
    let running = custodian_reap(0, 7, true, None, 10, 4);
    let observe = custodian_reap(-1, 7, false, None, 10, 4);
    let empty = custodian_reap(-1, 7, true, Some(Some(10)), 10, 4);
    let retry = custodian_reap(-1, 7, true, Some(Some(4)), 10, 4);
    let refused = custodian_reap(-1, 7, false, Some(None), 10, 4);
    assert!(
        watched == CustodianReap::CheckAgain(true)
            && foreign == CustodianReap::CheckAgain(false)
            && running == CustodianReap::ChildrenRunning(true)
            && observe == CustodianReap::ObserveError
            && empty == CustodianReap::Empty(true)
            && retry == CustodianReap::CheckAgain(true)
            && refused == CustodianReap::Refuse
    );
}

#[test]
fn custodian_stdio_contract() {
    let plan = custodian_stdio();
    assert!(
        plan == CustodianStdio {
            path: "/dev/null",
            read: true,
            write: true,
            descriptors: [0, 1, 2]
        }
    );
}

#[test]
fn custodian_launch_contract() {
    let plan = custodian_launch(7u64, 9u64, 11u64);
    assert!(plan.program == 7 && plan.args == 9 && plan.scrub == 11 && plan.group == 0);
}

#[test]
fn custodian_descriptor_contract() {
    let zero = custodian_descriptor(0);
    let open = custodian_descriptor(7);
    let refused = custodian_descriptor(-1);
    assert!(zero == Some(0i32) && open == Some(7i32) && refused.is_none());
}
