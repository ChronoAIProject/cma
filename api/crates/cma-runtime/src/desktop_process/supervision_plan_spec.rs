use crate::desktop_lifecycle::desktop_end_observed_rule;

verus! {

pub open spec fn supervised_start_rule<T>(owner: &DesktopLaunchOwner<T>, shutdown: Option<bool>, action: SupervisedStart) -> bool {
    &&& (action is ObserveShutdown) <==> (owner is Starting && shutdown is None)
    &&& (action is Start) <==> (owner is Starting && shutdown == Some(false))
}

pub open spec fn supervised_initial_gate_rule<T>(shutdown: bool, gate: T, task: Option<T>) -> bool {
    &&& (task is None) <==> shutdown
    &&& task matches Some(retained) ==> retained == gate
}

pub open spec fn supervised_shutdown_rule<T>(owner: &DesktopLaunchOwner<T>, action: SupervisedShutdownStep) -> bool {
    (action is Join) <==> owner is Running
}

pub open spec fn supervised_cleanup_result_rule<E, D>(end: DesktopEnd<E>, result: Result<(), E>, delay: Option<D>, action: SupervisedCleanup<E, D>) -> bool {
    &&& result matches Err(error) ==> action == SupervisedCleanup::Fence(error)
    &&& result is Ok ==> {
        &&& (action is Done) <==> end is Shutdown
        &&& end is Exit ==> action == SupervisedCleanup::Exited(delay)
        &&& end is StartupTimeout ==> action == SupervisedCleanup::TimedOut(delay)
        &&& end is Uncertain ==> action is Unconfirmed
    }
}

pub open spec fn supervised_retry_budget_rule<D>(delay: Option<D>, retry: SupervisedRetry<D>) -> bool {
    &&& (retry is Exhausted) <==> delay is None
    &&& retry matches SupervisedRetry::Delay(interval) ==> delay == Some(interval)
}

pub open spec fn supervised_probe_rule<T, E>(observed: Result<T, E>, action: SupervisedProbe<T>) -> bool {
    &&& action matches SupervisedProbe::ConfirmDeadline(listener) ==> observed == Ok(listener)
    &&& action matches SupervisedProbe::Wait(delay) ==> observed is Err && delay == 100
}

pub open spec fn supervised_retention_rule<T, E, B>(result: Result<T, DesktopEnd<E>>, backend: Option<B>, readiness: SupervisedReadiness<T, E, B>) -> bool {
    &&& readiness.retained == backend
    &&& readiness.result == result
}

pub open spec fn supervised_startup_refusal_rule<E>(end: &DesktopEnd<E>, label: Option<&str>) -> bool {
    &&& (label is Some) <==> (end is Exit || end is StartupTimeout)
    &&& label matches Some(reason) ==> {
        &&& end is Exit ==> reason@ == "launcher_exit"@
        &&& end is StartupTimeout ==> reason@ == "deadline"@
    }
}

pub open spec fn supervised_first_generation_rule(attempt: u64, first: bool) -> bool {
    first <==> attempt == 0
}

pub open spec fn supervised_publication_rule<G, C>(generation: G, confirmed: Option<C>, effects: [SupervisedPublication<G, C>; 2]) -> bool {
    &&& effects@[0] == SupervisedPublication::Show(generation)
    &&& confirmed is None ==> effects@[1] is Complete
    &&& confirmed matches Some(reply) ==> effects@[1] == SupervisedPublication::Confirm(reply)
}

pub open spec fn supervised_startup_wake_rule<T, E>(wake: SupervisedStartupWake<T, E>, effect: Result<T, DesktopEnd<E>>) -> bool {
    &&& wake is Shutdown ==> effect == Err(DesktopEnd::Shutdown)
    &&& wake is Deadline ==> effect == Err(DesktopEnd::StartupTimeout)
    &&& wake matches SupervisedStartupWake::Ready(observed) ==> effect == observed
    &&& wake matches SupervisedStartupWake::Launcher(result) ==> (effect matches Err(end) && desktop_end_observed_rule(result, end))
}

pub open spec fn supervised_active_wake_rule<E>(wake: SupervisedActiveWake<E>, end: DesktopEnd<E>) -> bool {
    &&& wake is Shutdown ==> end is Shutdown
    &&& wake matches SupervisedActiveWake::Launcher(result) ==> desktop_end_observed_rule(result, end)
}

pub open spec fn supervised_retry_wait_rule(shutdown: bool, wait: bool) -> bool {
    wait <==> !shutdown
}

pub open spec fn supervised_probe_deadline_rule(remaining: Option<u128>, confirm: bool) -> bool {
    confirm <==> (remaining matches Some(nanos) && nanos > 0)
}

pub open spec fn supervised_fence_effects_rule<E>(error: E, effects: [SupervisedFenceEffect<E>; 4]) -> bool {
    &&& effects@[0] is MarkFailed
    &&& effects@[1] == SupervisedFenceEffect::Report(error)
    &&& effects@[2] is Fence
    &&& effects@[3] is AwaitShutdown
}

}
