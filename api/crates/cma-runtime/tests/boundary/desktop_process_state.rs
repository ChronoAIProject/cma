use cma_runtime::desktop_process_state::*;

#[test]
fn desktop_legacy_status_contract() {
    let ready = desktop_legacy_status(&LegacyState::Ready(7u64), None, false);
    let exited = desktop_legacy_status(&LegacyState::Ready(7u64), None, true);
    let starting = desktop_legacy_status(&LegacyState::<u64>::Starting, None, false);
    assert!(
        ready == DesktopState::Ready
            && exited == DesktopState::Failed
            && starting == DesktopState::Starting
    );
}

#[test]
fn desktop_legacy_generation_contract() {
    let state = LegacyState::Ready(7u64);
    let starting = LegacyState::<u64>::Starting;
    let ready = desktop_legacy_generation(&state, None, false);
    let ended = desktop_legacy_generation(&state, Some(Err(())), false);
    let pending = desktop_legacy_generation(&starting, None, false);
    assert!(
        ready == Ok(&7u64)
            && ended == Err(DesktopUnavailable { retryable: false })
            && pending == Err(DesktopUnavailable { retryable: true })
    );
}

#[test]
fn desktop_supervised_status_contract() {
    let running = desktop_supervised_status(&SupervisedState::Ready(7u64), Some(Ok(false)));
    let expired = desktop_supervised_status(&SupervisedState::Ready(7u64), Some(Err(())));
    let failed = desktop_supervised_status(&SupervisedState::<u64>::Failed, None);
    assert!(
        running == DesktopState::Ready
            && expired == DesktopState::Restarting
            && failed == DesktopState::Failed
    );
}

#[test]
fn desktop_supervised_generation_contract() {
    let state = SupervisedState::Ready(7u64);
    let failed = SupervisedState::<u64>::Failed;
    let ready = desktop_supervised_generation(&state, Some(Ok(false)));
    let expired = desktop_supervised_generation(&state, Some(Err(())));
    let refused = desktop_supervised_generation(&failed, None);
    assert!(
        ready == Ok(&7u64)
            && expired == Err(DesktopUnavailable { retryable: true })
            && refused == Err(DesktopUnavailable { retryable: false })
    );
}

#[test]
fn desktop_observe_legacy_child_contract() {
    let native_child = desktop_observe_legacy_child(&None::<u64>);
    let fixture = desktop_observe_legacy_child(&Some(7u64));
    assert!(native_child && !fixture);
}

#[test]
fn desktop_legacy_ready_contract() {
    let ready = desktop_legacy_ready(Some(Ok(false)), false);
    let invalidated = desktop_legacy_ready(Some(Err(())), false);
    let exited = desktop_legacy_ready(None, true);
    assert!(ready && !invalidated && !exited);
}

#[test]
fn desktop_child_exited_contract() {
    let active = desktop_child_exited(Some(false));
    let exited = desktop_child_exited(Some(true));
    let absent = desktop_child_exited(None);
    assert!(!active && exited && absent);
}

#[test]
fn desktop_invalidation_contract() {
    let held = desktop_invalidation(Some(7u64));
    let absent = desktop_invalidation(None::<u64>);
    assert!(held == DesktopInvalidation::Watch(7u64) && absent == DesktopInvalidation::Pending);
}

#[test]
fn desktop_legacy_launch_contract() {
    let state = LegacyState::<u64>::Starting;
    let read_shutdown = desktop_legacy_launch::<u64, u64>(&None, None, None);
    let read_state = desktop_legacy_launch::<u64, u64>(&None, Some(false), None);
    let open = desktop_legacy_launch(&None::<u64>, Some(false), Some(&state));
    let occupied = desktop_legacy_launch::<u64, u64>(&Some(7), None, None);
    let stopped = desktop_legacy_launch::<u64, u64>(&None, Some(true), None);
    let failed =
        desktop_legacy_launch(&None::<u64>, Some(false), Some(&LegacyState::<u64>::Failed));
    assert!(
        read_shutdown == DesktopLaunchMonitor::ReadShutdown
            && read_state == DesktopLaunchMonitor::ReadState
            && open == DesktopLaunchMonitor::Start
            && occupied == DesktopLaunchMonitor::Ignore
            && stopped == DesktopLaunchMonitor::Ignore
            && failed == DesktopLaunchMonitor::Ignore
    );
}

#[test]
fn desktop_spawn_claim_contract() {
    let available = desktop_spawn_claim::<u8, u8>(Ok(0));
    let closed = desktop_spawn_claim::<u8, u8>(Err(2));
    assert!(available && !closed);
}

#[test]
fn desktop_mode_contract() {
    let yes = desktop_mode(true, true);
    let unsupported = desktop_mode(false, true);
    let disabled = desktop_mode(true, false);
    assert!(yes && !unsupported && !disabled);
}

#[test]
fn desktop_start_error_contract() {
    let ready = desktop_start_error::<u64, u64>(Ok(7));
    let failure = desktop_start_error::<u64, u64>(Err(5));
    assert!(ready == Ok(7u64) && failure == Err(("desktop_start_failed", 5u64)));
}

#[test]
fn desktop_pre_exec_contract() {
    let session = desktop_pre_exec(7);
    let subreaper = desktop_pre_exec(0);
    let failed = desktop_pre_exec(-1i32);
    assert!(session && subreaper && !failed);
}

#[test]
fn desktop_spawn_transition_contract() {
    let claim = desktop_spawn_transition(DesktopSpawnTransition::Claim);
    let release = desktop_spawn_transition(DesktopSpawnTransition::Release);
    let close = desktop_spawn_transition(DesktopSpawnTransition::Close);
    assert!(claim == (Some(0u8), 1u8) && release == (Some(1u8), 0u8) && close == (None, 2u8));
}

#[test]
fn desktop_next_attempt_contract() {
    let early = desktop_next_attempt(7);
    let last = desktop_next_attempt(u64::MAX);
    assert!(early == 8 && last == u64::MAX);
}
