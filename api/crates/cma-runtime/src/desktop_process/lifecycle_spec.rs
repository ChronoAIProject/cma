verus! {

pub open spec fn desktop_end_observed_rule<E>(observation: Result<(), E>, end: DesktopEnd<E>) -> bool {
    &&& (end is Exit) <==> observation is Ok
    &&& end matches DesktopEnd::Uncertain(error) ==> (observation matches Err(source) && error == source)
    &&& end is Exit || end is Uncertain
}

pub open spec fn desktop_restart_failure_rule<E>(end: &DesktopEnd<E>, counted: bool) -> bool {
    counted <==> (end is Exit || end is StartupTimeout)
}

pub open spec fn desktop_restart_visibility_rule<E, D>(end: &DesktopEnd<E>, delay: &Option<D>, restarting: bool) -> bool {
    !restarting <==> (delay is None && !(end is Shutdown))
}

pub open spec fn desktop_cleanup_rule<E>(end: &DesktopEnd<E>, step: DesktopCleanup<'_, E>) -> bool {
    &&& (step is Fence) <==> end is Uncertain
    &&& step matches DesktopCleanup::Fence(reason) ==> (end matches DesktopEnd::Uncertain(error) && reason == &error)
    &&& step matches DesktopCleanup::ConfirmReaped { wait_for_stop } ==> wait_for_stop == !(end is Exit)
}

pub open spec fn desktop_start_outcome_rule<T, E>(observed: Result<Option<T>, E>, step: DesktopStartOutcome<T, E>) -> bool {
    &&& (step is Stopped) <==> (observed matches Ok(selected) && selected is None)
    &&& step matches DesktopStartOutcome::Started(process) ==> (observed matches Ok(selected) && selected == Some(process))
    &&& step matches DesktopStartOutcome::Failed(error) ==> (observed matches Err(original) && error == original)
}

pub open spec fn desktop_launch_owner_rule<T>(owner: &DesktopLaunchOwner<T>, allowed: bool) -> bool {
    allowed <==> (owner is Starting)
}

pub open spec fn desktop_ready_deadline_rule<T>(value: T, remaining: Option<u128>, ready: Option<T>) -> bool {
    &&& (ready is Some) <==> (remaining matches Some(nanos) && nanos > 0)
    &&& ready matches Some(selected) ==> selected == value
}

pub open spec fn desktop_publish_generation_rule(shutdown: bool, allowed: bool) -> bool {
    allowed <==> !shutdown
}

pub open spec fn desktop_reap_step_rule(
    status: i32, error: Option<i32>, no_child: i32, interrupted: i32, step: DesktopReapStep,
) -> bool {
    &&& (step is ObserveAgain) <==> status == 0
    &&& (step is Complete) <==> status < 0 && error == Some(no_child)
    &&& (step is Retry) <==> (status > 0 || status < 0 && error != Some(no_child) && error == Some(interrupted))
}

pub open spec fn desktop_descendant_rule(guardian: i32, observed: i32, parent: i32, state: char, target: Option<i32>) -> bool {
    &&& (target is Some) <==> (parent == guardian && state != 'Z' && state != 'X')
    &&& target matches Some(pid) ==> pid == observed
}

pub open spec fn desktop_signal_error_rule(status: i32, errno: Option<i32>, missing: i32, failed: bool) -> bool {
    !failed <==> (status != -1 || errno == Some(missing))
}

pub open spec fn desktop_drop_target_rule(supervised: bool, current: Option<u32>, step: DesktopDropStep) -> bool {
    &&& (step is CloseGuardian) <==> supervised
    &&& (step is Signal) <==> (!supervised && (current matches Some(raw) && raw <= i32::MAX as u32))
    &&& step matches DesktopDropStep::Signal(target) ==> (current matches Some(raw) && target as int + raw as int == 0)
}

pub open spec fn desktop_cleanup_events_rule(stopped: bool, stop: u8, reaped: u8, events: (Option<u8>, u8)) -> bool {
    &&& (events.0 is None) <==> stopped
    &&& events.0 matches Some(expected) ==> expected == stop
    &&& events.1 == reaped
}

pub open spec fn desktop_guardian_success_rule(observed: Option<i32>, terminal: bool) -> bool {
    terminal <==> (observed matches Some(code) && code == 0)
}

pub open spec fn desktop_retry_ready_rule(wake: DesktopRetryWake, active: bool) -> bool {
    active <==> (wake is Elapsed)
}

}
