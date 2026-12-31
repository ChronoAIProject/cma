use crate::desktop_process_identity::desktop_generation_active_rule;

verus! {

pub open spec fn desktop_legacy_ready_rule(invalidation: Option<Result<bool, ()>>, exited: bool, ready: bool) -> bool {
    ready <==> desktop_generation_active_rule(invalidation, true) && !exited
}

pub open spec fn desktop_legacy_status_rule<T>(state: &LegacyState<T>, invalidation: Option<Result<bool, ()>>, exited: bool, status: DesktopState) -> bool {
    &&& (status is Starting) <==> state is Starting
    &&& (status is Ready) <==> (state is Ready && desktop_legacy_ready_rule(invalidation, exited, true))
    &&& !(status is Restarting)
}

pub open spec fn desktop_legacy_generation_rule<T>(state: &LegacyState<T>, invalidation: Option<Result<bool, ()>>, exited: bool, generation: Result<&T, DesktopUnavailable>) -> bool {
    &&& (generation is Ok) <==> (state is Ready && desktop_legacy_ready_rule(invalidation, exited, true))
    &&& generation matches Ok(found) ==> (state matches LegacyState::Ready(retained) && found == &retained)
    &&& generation matches Err(refusal) ==> refusal.retryable == (state is Starting)
}

pub open spec fn desktop_supervised_status_rule<T>(state: &SupervisedState<T>, invalidation: Option<Result<bool, ()>>, status: DesktopState) -> bool {
    &&& (status is Starting) <==> state is Starting
    &&& (status is Failed) <==> state is Failed
    &&& (status is Ready) <==> (state is Ready && desktop_generation_active_rule(invalidation, true))
}

pub open spec fn desktop_supervised_generation_rule<T>(state: &SupervisedState<T>, invalidation: Option<Result<bool, ()>>, generation: Result<&T, DesktopUnavailable>) -> bool {
    &&& (generation is Ok) <==> (state is Ready && desktop_generation_active_rule(invalidation, true))
    &&& generation matches Ok(found) ==> (state matches SupervisedState::Ready(retained) && found == &retained)
    &&& generation matches Err(refusal) ==> refusal.retryable == !(state is Failed)
}

pub open spec fn desktop_observe_legacy_child_rule<T>(watch: &Option<T>, eligible: bool) -> bool {
    !eligible <==> watch is Some
}

pub open spec fn desktop_child_exited_rule(observed: Option<bool>, exited: bool) -> bool {
    !exited <==> observed == Some(false)
}

pub open spec fn desktop_invalidation_rule<T>(invalidation: Option<T>, watcher: DesktopInvalidation<T>) -> bool {
    &&& (watcher is Pending) <==> invalidation is None
    &&& watcher matches DesktopInvalidation::Watch(signal) ==> invalidation == Some(signal)
}

pub open spec fn desktop_legacy_launch_rule<T, G>(
    task: &Option<T>, shutdown: Option<bool>, state: Option<&LegacyState<G>>, monitor: DesktopLaunchMonitor,
) -> bool {
    &&& (monitor is ReadShutdown) <==> (task is None && shutdown is None)
    &&& (monitor is ReadState) <==> (task is None && shutdown == Some(false) && state is None)
    &&& (monitor is Start) <==> (task is None && shutdown == Some(false)
        && (state matches Some(observed) && observed is Starting))
}

pub open spec fn desktop_spawn_claim_rule<S, E>(observed: Result<S, E>, claimed: bool) -> bool {
    !claimed <==> observed is Err
}

pub open spec fn desktop_mode_rule(supported: bool, enabled: bool, group: bool) -> bool {
    !group <==> !supported || !enabled
}

pub open spec fn desktop_start_error_rule<T, E>(observed: Result<T, E>, spawned: Result<T, (&str, E)>) -> bool {
    &&& spawned matches Ok(value) ==> observed == Ok(value)
    &&& spawned matches Err((code, error)) ==> code@ == "desktop_start_failed"@ && observed == Err(error)
}

pub open spec fn desktop_pre_exec_rule(status: i32, admit: bool) -> bool {
    !admit <==> status == -1
}

pub open spec fn desktop_spawn_transition_rule(transition: DesktopSpawnTransition, write: (Option<u8>, u8)) -> bool {
    &&& (transition is Claim) ==> write == (Some(0u8), 1u8)
    &&& (transition is Release) ==> write == (Some(1u8), 0u8)
    &&& (transition is Close) ==> write == (None, 2u8)
}

pub open spec fn desktop_next_attempt_rule(attempt: u64, next: u64) -> bool {
    &&& next >= attempt
    &&& (next == attempt) <==> attempt == u64::MAX
    &&& next <= attempt as int + 1
}

}
