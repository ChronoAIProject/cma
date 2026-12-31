use cma_runtime::slot_custody_plan::*;

use vstd::prelude::*;

verus! {

pub fn check_exit() {
    let empty = custodian_exit(Some(0), None, 15, 10);
    let unclosed = custodian_exit(Some(70), Some(15), 15, 10);
    let stopped = custodian_exit(None, Some(10), 15, 10);
    let lost = custodian_exit(Some(149), None, 15, 10);
    let failed_start = custodian_exit(Some(150), None, 15, 10);
    assert(empty == CustodianExit::Closed && unclosed == CustodianExit::NotEmptied && stopped == CustodianExit::Closed && lost == CustodianExit::CustodyLost && failed_start == CustodianExit::Closed); // checks custodian_exit_rule as custodyctl-exit with slot_custody_plan_client::check_exit in slot_custody_plan::custodian_exit_contract
}

pub fn check_exit_errno() {
    let absent = custodian_not_started(Some(149));
    let unknown = custodian_not_started(Some(150));
    let explicit = custodian_not_started(Some(152));
    assert(absent.is_none() && unknown == Some(0i32) && explicit == Some(2i32)); // checks custodian_not_started_rule as custodyctl-exit-errno with slot_custody_plan_client::check_exit_errno in slot_custody_plan::custodian_not_started_contract
}

pub fn check_errno_exit() {
    let low = custodian_failure_status(Some(1));
    let high = custodian_failure_status(Some(105));
    let large = custodian_failure_status(Some(106));
    let missing = custodian_failure_status(None);
    assert(low == 151 && high == 255 && large == 150 && missing == 150); // checks custodian_failure_status_rule as custodyctl-errno-exit with slot_custody_plan_client::check_errno_exit in slot_custody_plan::custodian_failure_status_contract
}

pub fn check_program() {
    let pinned = custodian_program::<u64, u64>(Ok(7), 2);
    let missing = custodian_program::<u64, u64>(Err((2, 9)), 2);
    let refused = custodian_program::<u64, u64>(Err((13, 9)), 2);
    assert(pinned == CustodianProgram::Resolved(7u64) && missing == CustodianProgram::CurrentExecutable && refused == CustodianProgram::Refuse(9u64)); // checks custodian_program_rule as custodyctl-program with slot_custody_plan_client::check_program in slot_custody_plan::custodian_program_contract
}

pub fn check_gone() {
    let missing = custodian_pidfd_gone(Some(3), 3);
    let refused = custodian_pidfd_gone(Some(9), 3);
    assert(missing && !refused); // checks custodian_pidfd_gone_rule as custodyctl-gone with slot_custody_plan_client::check_gone in slot_custody_plan::custodian_pidfd_gone_contract
}

pub fn check_zero() {
    let success = custodian_zero_status(0);
    let refused = custodian_zero_status(-1);
    let other = custodian_zero_status(1);
    assert(success && !refused && !other); // checks custodian_zero_status_rule as custodyctl-zero with slot_custody_plan_client::check_zero in slot_custody_plan::custodian_zero_status_contract
}

pub fn check_signal_flags() {
    let immediate = custodian_signal_flags(10, 10, 17);
    let child = custodian_signal_flags(17, 10, 17);
    let term = custodian_signal_flags(15, 10, 17);
    assert(immediate.end_grace && immediate.close && !child.end_grace && !child.close && !term.end_grace && term.close); // checks custodian_signal_flags_rule as custodyctl-signal-flags with slot_custody_plan_client::check_signal_flags in slot_custody_plan::custodian_signal_flags_contract
}

pub fn check_wake() {
    let ready = custodian_signal_wake(0);
    let absent = custodian_signal_wake(-1);
    assert(ready == Some((0i32, 1u8)) && absent.is_none()); // checks custodian_signal_wake_rule as custodyctl-wake with slot_custody_plan_client::check_wake in slot_custody_plan::custodian_signal_wake_contract
}

pub fn check_handlers() {
    assert((8i32 | 4i32) == 12i32) by (bit_vector);
    let rules = custodian_signal_handlers(17, 15, 10, 8, 4);
    assert(rules@[0] == (17i32, 12i32) && rules@[1] == (15i32, 8i32) && rules@[2] == (10i32, 8i32)); // checks custodian_signal_handlers_rule as custodyctl-handlers with slot_custody_plan_client::check_handlers in slot_custody_plan::custodian_signal_handlers_contract
}

pub fn check_subreaper() {
    let enabled = custodian_subreaper(0, 1);
    let absent = custodian_subreaper(0, 0);
    let refused = custodian_subreaper(-1, 1);
    assert(enabled && !absent && !refused); // checks custodian_subreaper_rule as custodyctl-subreaper with slot_custody_plan_client::check_subreaper in slot_custody_plan::custodian_subreaper_contract
}

pub fn check_wait() {
    let retained = custodian_wait::<u64>(Ok((false, false)));
    let exited = custodian_wait::<u64>(Ok((true, false)));
    let empty = custodian_wait::<u64>(Ok((false, true)));
    let refused = custodian_wait(Err(7u64));
    assert(retained && !exited && !empty && !refused); // checks custodian_wait_rule as custodyctl-wait with slot_custody_plan_client::check_wait in slot_custody_plan::custodian_wait_contract
}

pub fn check_poll() {
    let zero = custodian_poll_timeout(0);
    let ordinary = custodian_poll_timeout(7);
    let too_large = custodian_poll_timeout(2147483648);
    assert(zero == 1 && ordinary == 7 && too_large == 2147483647); // checks custodian_poll_timeout_rule as custodyctl-poll with slot_custody_plan_client::check_poll in slot_custody_plan::custodian_poll_timeout_contract
}

pub fn check_reap() {
    let watched = custodian_reap(7, 7, false, None, 10, 4);
    let foreign = custodian_reap(8, 7, false, None, 10, 4);
    let running = custodian_reap(0, 7, true, None, 10, 4);
    let observe = custodian_reap(-1, 7, false, None, 10, 4);
    let empty = custodian_reap(-1, 7, true, Some(Some(10)), 10, 4);
    let retry = custodian_reap(-1, 7, true, Some(Some(4)), 10, 4);
    let refused = custodian_reap(-1, 7, false, Some(None), 10, 4);
    assert(watched == CustodianReap::CheckAgain(true) && foreign == CustodianReap::CheckAgain(false) && running == CustodianReap::ChildrenRunning(true) && observe == CustodianReap::ObserveError && empty == CustodianReap::Empty(true) && retry == CustodianReap::CheckAgain(true) && refused == CustodianReap::Refuse); // checks custodian_reap_rule as custodyctl-reap with slot_custody_plan_client::check_reap in slot_custody_plan::custodian_reap_contract
}

pub fn check_stdio() {
    let plan = custodian_stdio();
    assert(plan.path@ == "/dev/null"@ && plan.read && plan.write && plan.descriptors@[0] == 0 && plan.descriptors@[1] == 1 && plan.descriptors@[2] == 2); // checks custodian_stdio_rule as custodyctl-stdio with slot_custody_plan_client::check_stdio in slot_custody_plan::custodian_stdio_contract
}

pub fn check_launch() {
    let plan = custodian_launch(7u64, 9u64, 11u64);
    assert(plan.program == 7 && plan.args == 9 && plan.scrub == 11 && plan.group == 0); // checks custodian_launch_rule as custodyctl-launch with slot_custody_plan_client::check_launch in slot_custody_plan::custodian_launch_contract
}

pub fn check_fd() {
    let zero = custodian_descriptor(0);
    let open = custodian_descriptor(7);
    let refused = custodian_descriptor(-1);
    assert(zero == Some(0i32) && open == Some(7i32) && refused.is_none()); // checks custodian_descriptor_rule as custodyctl-fd with slot_custody_plan_client::check_fd in slot_custody_plan::custodian_descriptor_contract
}

}
