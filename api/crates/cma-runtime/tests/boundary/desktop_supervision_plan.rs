use cma_runtime::desktop_lifecycle::{DesktopEnd, DesktopLaunchOwner};
use cma_runtime::desktop_supervision_plan::*;

#[test]
fn supervised_start_contract() {
    let observe = supervised_start(&DesktopLaunchOwner::<u64>::Starting, None);
    let ready = supervised_start(&DesktopLaunchOwner::<u64>::Starting, Some(false));
    let stopped = supervised_start(&DesktopLaunchOwner::<u64>::Starting, Some(true));
    let running = supervised_start(&DesktopLaunchOwner::Running(7u64), None);
    assert!(
        observe == SupervisedStart::ObserveShutdown
            && ready == SupervisedStart::Start
            && stopped == SupervisedStart::Ignore
            && running == SupervisedStart::Ignore
    );
}

#[test]
fn supervised_initial_gate_contract() {
    let launch = supervised_initial_gate(false, 7u64);
    let cancelled = supervised_initial_gate(true, 9u64);
    assert!(launch == Some(7u64) && cancelled.is_none());
}

#[test]
fn supervised_shutdown_contract() {
    let starting = supervised_shutdown(&DesktopLaunchOwner::<u64>::Starting);
    let running = supervised_shutdown(&DesktopLaunchOwner::Running(7u64));
    assert!(starting == SupervisedShutdownStep::Stop && running == SupervisedShutdownStep::Join);
}

#[test]
fn supervised_cleanup_result_contract() {
    let fenced = supervised_cleanup_result(DesktopEnd::Uncertain(7u64), Err(9u64), Some(3u64));
    let cancelled = supervised_cleanup_result(DesktopEnd::<u64>::Shutdown, Ok(()), None::<u64>);
    let exited = supervised_cleanup_result(DesktopEnd::<u64>::Exit, Ok(()), Some(7u64));
    let timed_out =
        supervised_cleanup_result(DesktopEnd::<u64>::StartupTimeout, Ok(()), Some(9u64));
    assert!(
        fenced == SupervisedCleanup::Fence(9u64)
            && cancelled == SupervisedCleanup::Done
            && exited == SupervisedCleanup::Exited(Some(7u64))
            && timed_out == SupervisedCleanup::TimedOut(Some(9u64))
    );
}

#[test]
fn supervised_retry_budget_contract() {
    let retry = supervised_retry_budget(Some(7u64));
    let exhausted = supervised_retry_budget(None::<u64>);
    assert!(retry == SupervisedRetry::Delay(7u64) && exhausted == SupervisedRetry::Exhausted);
}

#[test]
fn supervised_probe_contract() {
    let done = supervised_probe::<u64, u64>(Ok(7));
    let refused = supervised_probe::<u64, u64>(Err(9));
    assert!(
        done == SupervisedProbe::ConfirmDeadline(7u64) && refused == SupervisedProbe::Wait(100)
    );
}

#[test]
fn supervised_retention_contract() {
    let ready = supervised_retention::<u64, u64, u64>(Ok(7), Some(9));
    let stopped = supervised_retention::<u64, u64, u64>(Err(DesktopEnd::Shutdown), Some(8));
    assert!(
        ready.retained == Some(9u64)
            && ready.result == Ok(7u64)
            && stopped.retained == Some(8u64)
            && stopped.result == Err(DesktopEnd::Shutdown)
    );
}

#[test]
fn supervised_startup_refusal_contract() {
    let exited = supervised_startup_refusal(&DesktopEnd::<u64>::Exit);
    let timeout = supervised_startup_refusal(&DesktopEnd::<u64>::StartupTimeout);
    let stopped = supervised_startup_refusal(&DesktopEnd::<u64>::Shutdown);
    assert!(exited == Some("launcher_exit") && timeout == Some("deadline") && stopped.is_none());
}

#[test]
fn supervised_first_generation_contract() {
    let first = supervised_first_generation(0);
    let replacement = supervised_first_generation(1);
    assert!(first && !replacement);
}

#[test]
fn supervised_publication_contract() {
    let notify = supervised_publication(7u64, Some(9u64));
    let quiet = supervised_publication(8u64, None::<u64>);
    assert!(
        notify
            == [
                SupervisedPublication::Show(7u64),
                SupervisedPublication::Confirm(9u64)
            ]
            && quiet
                == [
                    SupervisedPublication::Show(8u64),
                    SupervisedPublication::Complete
                ]
    );
}

#[test]
fn supervised_startup_wake_contract() {
    let shutdown = supervised_startup_wake::<u64, u64>(SupervisedStartupWake::Shutdown);
    let refused = supervised_startup_wake::<u64, u64>(SupervisedStartupWake::Launcher(Err(9)));
    let deadline = supervised_startup_wake::<u64, u64>(SupervisedStartupWake::Deadline);
    let ready = supervised_startup_wake::<u64, u64>(SupervisedStartupWake::Ready(Ok(7)));
    assert!(
        shutdown == Err(DesktopEnd::Shutdown)
            && refused == Err(DesktopEnd::Uncertain(9u64))
            && deadline == Err(DesktopEnd::StartupTimeout)
            && ready == Ok(7u64)
    );
}

#[test]
fn supervised_active_wake_contract() {
    let shutdown = supervised_active_wake::<u64>(SupervisedActiveWake::Shutdown);
    let exited = supervised_active_wake::<u64>(SupervisedActiveWake::Launcher(Ok(())));
    let uncertain = supervised_active_wake::<u64>(SupervisedActiveWake::Launcher(Err(9)));
    assert!(
        shutdown == DesktopEnd::Shutdown
            && exited == DesktopEnd::Exit
            && uncertain == DesktopEnd::Uncertain(9u64)
    );
}

#[test]
fn supervised_retry_wait_contract() {
    let waiting = supervised_retry_wait(false);
    let closing = supervised_retry_wait(true);
    assert!(waiting && !closing);
}

#[test]
fn supervised_probe_deadline_contract() {
    let before = supervised_probe_deadline(Some(1));
    let exactly = supervised_probe_deadline(Some(0));
    let after = supervised_probe_deadline(None);
    assert!(before && !exactly && !after);
}

#[test]
fn supervised_fence_effects_contract() {
    let effects = supervised_fence_effects(7u64);
    assert!(
        effects
            == [
                SupervisedFenceEffect::MarkFailed,
                SupervisedFenceEffect::Report(7u64),
                SupervisedFenceEffect::Fence,
                SupervisedFenceEffect::AwaitShutdown
            ]
    );
}
