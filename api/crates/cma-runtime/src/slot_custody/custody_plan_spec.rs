verus! {

pub open spec fn custodian_exit_rule(code: Option<i32>, signal: Option<i32>, term: i32, immediate: i32, closed: CustodianExit) -> bool {
    let completed = code == Some(0) || (code matches Some(number) && number >= 150);
    &&& (closed is NotEmptied) <==> code == Some(70)
    &&& (closed is Closed) <==> (completed || (code != Some(70) && (signal == Some(term) || signal == Some(immediate))))
}

pub open spec fn custodian_not_started_rule(code: Option<i32>, errno: Option<i32>) -> bool {
    &&& (errno is Some) <==> (code matches Some(number) && number >= 150)
    &&& errno matches Some(detail) ==> code matches Some(number) && detail as int + 150 == number
}

pub open spec fn custodian_failure_status_rule(errno: Option<i32>, status: i32) -> bool {
    let encoded = errno matches Some(number) && 1 <= number <= 105;
    &&& !encoded ==> status == 150
    &&& encoded ==> status as int == errno->Some_0 + 150
}

pub open spec fn custodian_program_rule<P, E>(observed: Result<P, (u32, E)>, missing: u32, program: CustodianProgram<P, E>) -> bool {
    &&& (program is CurrentExecutable) <==> (observed matches Err((kind, _)) && kind == missing)
    &&& program matches CustodianProgram::Resolved(path) ==> observed == Ok(path)
    &&& program matches CustodianProgram::Refuse(error) ==> observed matches Err((kind, original)) && kind != missing && error == original
}

pub open spec fn custodian_pidfd_gone_rule(observed: Option<i32>, no_process: i32, gone: bool) -> bool {
    gone <==> observed == Some(no_process)
}

pub open spec fn custodian_zero_status_rule(result: isize, sent: bool) -> bool {
    sent <==> result == 0
}

pub open spec fn custodian_signal_flags_rule(signal: i32, immediate: i32, child: i32, flags: CustodianSignalFlags) -> bool {
    &&& flags.end_grace <==> signal == immediate
    &&& flags.close <==> signal != child
}

pub open spec fn custodian_signal_wake_rule(fd: i32, wake: Option<(i32, u8)>) -> bool {
    &&& (wake is None) <==> fd < 0
    &&& wake matches Some((pipe, byte)) ==> pipe == fd && byte == 1
}

pub open spec fn custodian_signal_handlers_rule(child: i32, term: i32, immediate: i32, restart: i32, no_child_stop: i32, plan: [(i32, i32); 3]) -> bool {
    &&& plan@[0] == (child, restart | no_child_stop)
    &&& plan@[1] == (term, restart)
    &&& plan@[2] == (immediate, restart)
}

pub open spec fn custodian_subreaper_rule(status: i32, setting: i32, enabled: bool) -> bool {
    enabled <==> (status, setting) == (0i32, 1i32)
}

pub open spec fn custodian_wait_rule<E>(observed: Result<(bool, bool), E>, keep: bool) -> bool {
    keep <==> observed == Ok((false, false))
}

pub open spec fn custodian_poll_timeout_rule(millis: u128, timeout: i32) -> bool {
    &&& timeout >= 1
    &&& millis == 0 ==> timeout == 1
    &&& 1 <= millis <= i32::MAX as u128 ==> timeout as int == millis as int
    &&& millis as int > i32::MAX as int ==> timeout == i32::MAX
}

pub open spec fn custodian_reap_rule(pid: i32, watched: i32, seen: bool, error: Option<Option<i32>>, empty: i32, interrupted: i32, next: CustodianReap) -> bool {
    &&& pid > 0 ==> next == CustodianReap::CheckAgain(seen || pid == watched)
    &&& pid == 0 ==> next == CustodianReap::ChildrenRunning(seen)
    &&& pid < 0 ==> {
        &&& error is None ==> next is ObserveError
        &&& error == Some(Some(empty)) ==> next == CustodianReap::Empty(seen)
        &&& empty != interrupted && error == Some(Some(interrupted)) ==> next == CustodianReap::CheckAgain(seen)
        &&& (error is Some && error != Some(Some(empty)) && error != Some(Some(interrupted))) ==> next is Refuse
    }
}

pub open spec fn custodian_stdio_rule(plan: CustodianStdio) -> bool {
    &&& plan.path@ == "/dev/null"@
    &&& plan.read
    &&& plan.write
    &&& plan.descriptors@[0] == 0
    &&& plan.descriptors@[1] == 1
    &&& plan.descriptors@[2] == 2
}

pub open spec fn custodian_launch_rule<P, A, S>(program: P, args: A, scrub: S, plan: CustodianLaunch<P, A, S>) -> bool {
    &&& plan.program == program
    &&& plan.args == args
    &&& plan.scrub == scrub
    &&& plan.group == 0
}

pub open spec fn custodian_descriptor_rule(native: i32, pin: Option<i32>) -> bool {
    &&& (pin is None) <==> native < 0
    &&& pin matches Some(fd) ==> fd == native
}

}
