//! Exit, descriptor and reaping decisions used by the Agent slot custodian.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("custody_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const EXIT_CLOSED: i32 = 0;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const EXIT_NOT_EMPTIED: i32 = 70;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const EXIT_NOT_STARTED: i32 = 150;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CustodianExit {
    Closed,
    NotEmptied,
    CustodyLost,
}

#[cfg_attr(verus_keep_ghost, verus_spec(closed => ensures custodian_exit_rule(code, signal, term, immediate, closed)))]
pub fn custodian_exit(
    code: Option<i32>,
    signal: Option<i32>,
    term: i32,
    immediate: i32,
) -> CustodianExit {
    match (code, signal) {
        (Some(EXIT_CLOSED), _) => CustodianExit::Closed,
        (Some(EXIT_NOT_EMPTIED), _) => CustodianExit::NotEmptied,
        (Some(code), _) if code >= EXIT_NOT_STARTED => CustodianExit::Closed,
        (_, Some(signal)) if signal == term || signal == immediate => CustodianExit::Closed,
        _ => CustodianExit::CustodyLost,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(errno => ensures custodian_not_started_rule(code, errno)))]
pub fn custodian_not_started(code: Option<i32>) -> Option<i32> {
    match code {
        Some(code) if code >= EXIT_NOT_STARTED => Some(code - EXIT_NOT_STARTED),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(status => ensures custodian_failure_status_rule(errno, status)))]
pub fn custodian_failure_status(errno: Option<i32>) -> i32 {
    match errno {
        Some(errno) if errno > 0 && errno < 256 - EXIT_NOT_STARTED => EXIT_NOT_STARTED + errno,
        _ => EXIT_NOT_STARTED,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CustodianProgram<P, E> {
    Resolved(P),
    CurrentExecutable,
    Refuse(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(program => ensures custodian_program_rule(observed, missing, program)))]
pub fn custodian_program<P, E>(
    observed: Result<P, (u32, E)>,
    missing: u32,
) -> CustodianProgram<P, E> {
    match observed {
        Ok(path) => CustodianProgram::Resolved(path),
        Err((kind, _)) if kind == missing => CustodianProgram::CurrentExecutable,
        Err((_, error)) => CustodianProgram::Refuse(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(gone => ensures custodian_pidfd_gone_rule(observed, no_process, gone)))]
pub fn custodian_pidfd_gone(observed: Option<i32>, no_process: i32) -> bool {
    observed == Some(no_process)
}

#[cfg_attr(verus_keep_ghost, verus_spec(sent => ensures custodian_zero_status_rule(result, sent)))]
pub fn custodian_zero_status(result: isize) -> bool {
    result == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct CustodianSignalFlags {
    pub end_grace: bool,
    pub close: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(flags => ensures custodian_signal_flags_rule(signal, immediate, child, flags)))]
pub fn custodian_signal_flags(signal: i32, immediate: i32, child: i32) -> CustodianSignalFlags {
    CustodianSignalFlags {
        end_grace: signal == immediate,
        close: signal != child,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(wake => ensures custodian_signal_wake_rule(fd, wake)))]
pub fn custodian_signal_wake(fd: i32) -> Option<(i32, u8)> {
    if fd >= 0 {
        Some((fd, 1))
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures custodian_signal_handlers_rule(child, term, immediate, restart, no_child_stop, plan)))]
pub fn custodian_signal_handlers(
    child: i32,
    term: i32,
    immediate: i32,
    restart: i32,
    no_child_stop: i32,
) -> [(i32, i32); 3] {
    [
        (child, restart | no_child_stop),
        (term, restart),
        (immediate, restart),
    ]
}

#[cfg_attr(verus_keep_ghost, verus_spec(enabled => ensures custodian_subreaper_rule(status, setting, enabled)))]
pub fn custodian_subreaper(status: i32, setting: i32) -> bool {
    status == 0 && setting == 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(keep => ensures custodian_wait_rule(observed, keep)))]
pub fn custodian_wait<E>(observed: Result<(bool, bool), E>) -> bool {
    matches!(observed, Ok((false, false)))
}

#[cfg_attr(verus_keep_ghost, verus_spec(timeout => ensures custodian_poll_timeout_rule(millis, timeout)))]
pub fn custodian_poll_timeout(millis: u128) -> i32 {
    if millis == 0 {
        1
    } else if millis > i32::MAX as u128 {
        i32::MAX
    } else {
        millis as i32
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CustodianReap {
    CheckAgain(bool),
    ChildrenRunning(bool),
    Empty(bool),
    ObserveError,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures custodian_reap_rule(pid, watched, seen, error, empty, interrupted, next)))]
pub fn custodian_reap(
    pid: i32,
    watched: i32,
    seen: bool,
    error: Option<Option<i32>>,
    empty: i32,
    interrupted: i32,
) -> CustodianReap {
    if pid > 0 {
        CustodianReap::CheckAgain(seen || pid == watched)
    } else if pid == 0 {
        CustodianReap::ChildrenRunning(seen)
    } else {
        match error {
            None => CustodianReap::ObserveError,
            Some(Some(number)) if number == empty => CustodianReap::Empty(seen),
            Some(Some(number)) if number == interrupted => CustodianReap::CheckAgain(seen),
            Some(_) => CustodianReap::Refuse,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct CustodianStdio {
    pub path: &'static str,
    pub read: bool,
    pub write: bool,
    pub descriptors: [i32; 3],
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures custodian_stdio_rule(plan)))]
pub fn custodian_stdio() -> CustodianStdio {
    CustodianStdio {
        path: "/dev/null",
        read: true,
        write: true,
        descriptors: [0, 1, 2],
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct CustodianLaunch<P, A, S> {
    pub program: P,
    pub args: A,
    pub scrub: S,
    pub group: i32,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures custodian_launch_rule(program, args, scrub, plan)))]
pub fn custodian_launch<P, A, S>(program: P, args: A, scrub: S) -> CustodianLaunch<P, A, S> {
    CustodianLaunch {
        program,
        args,
        scrub,
        group: 0,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(pin => ensures custodian_descriptor_rule(native, pin)))]
pub fn custodian_descriptor(native: i32) -> Option<i32> {
    if native >= 0 {
        Some(native)
    } else {
        None
    }
}
