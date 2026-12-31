use cma_runtime::desktop_lifecycle::*;

#[test]
fn desktop_end_observed_contract() {
    let exit = desktop_end_observed::<u64>(Ok(()));
    let bad = desktop_end_observed(Err(7u64));
    assert!(exit == DesktopEnd::Exit && bad == DesktopEnd::Uncertain(7u64));
}

#[test]
fn desktop_restart_failure_contract() {
    let exit = desktop_restart_failure(&DesktopEnd::<u64>::Exit);
    let timeout = desktop_restart_failure(&DesktopEnd::<u64>::StartupTimeout);
    let stop = desktop_restart_failure(&DesktopEnd::<u64>::Shutdown);
    let uncertain = desktop_restart_failure(&DesktopEnd::Uncertain(7u64));
    assert!(exit && timeout && !stop && !uncertain);
}

#[test]
fn desktop_restart_visibility_contract() {
    let retry = desktop_restart_visibility(&DesktopEnd::<u64>::Exit, &Some(17u64));
    let exhausted = desktop_restart_visibility(&DesktopEnd::<u64>::Exit, &None::<u64>);
    let stop = desktop_restart_visibility(&DesktopEnd::<u64>::Shutdown, &None::<u64>);
    assert!(retry && !exhausted && stop);
}

#[test]
fn desktop_cleanup_contract() {
    let exited = DesktopEnd::<u64>::Exit;
    let timeout = DesktopEnd::<u64>::StartupTimeout;
    let error = DesktopEnd::Uncertain(7u64);
    let direct = desktop_cleanup(&exited);
    let observed = desktop_cleanup(&timeout);
    let fenced = desktop_cleanup(&error);
    assert!(
        direct
            == DesktopCleanup::ConfirmReaped {
                wait_for_stop: false
            }
            && observed
                == DesktopCleanup::ConfirmReaped {
                    wait_for_stop: true
                }
            && fenced == DesktopCleanup::Fence(&7u64)
    );
}

#[test]
fn desktop_start_outcome_contract() {
    let started = desktop_start_outcome::<u64, u64>(Ok(Some(7)));
    let stopped = desktop_start_outcome::<u64, u64>(Ok(None));
    let failed = desktop_start_outcome::<u64, u64>(Err(9));
    assert!(
        started == DesktopStartOutcome::Started(7u64)
            && stopped == DesktopStartOutcome::Stopped
            && failed == DesktopStartOutcome::Failed(9u64)
    );
}

#[test]
fn desktop_launch_owner_contract() {
    let launch = desktop_launch_owner(&DesktopLaunchOwner::<u64>::Starting);
    let busy = desktop_launch_owner(&DesktopLaunchOwner::Running(17u64));
    let stopped = desktop_launch_owner(&DesktopLaunchOwner::<u64>::Stopped);
    assert!(launch && !busy && !stopped);
}

#[test]
fn desktop_ready_deadline_contract() {
    let ready = desktop_ready_deadline(7u64, Some(1));
    let expired = desktop_ready_deadline(7u64, Some(0));
    let absent = desktop_ready_deadline(7u64, None);
    assert!(ready == Some(7u64) && expired.is_none() && absent.is_none());
}

#[test]
fn desktop_publish_generation_contract() {
    let ready = desktop_publish_generation(false);
    let stopped = desktop_publish_generation(true);
    assert!(ready && !stopped);
}

#[test]
fn desktop_reap_step_contract() {
    let child = desktop_reap_step(7, None, 10, 4);
    let running = desktop_reap_step(0, None, 10, 4);
    let empty = desktop_reap_step(-1, Some(10), 10, 4);
    let retry = desktop_reap_step(-1, Some(4), 10, 4);
    let refused = desktop_reap_step(-1, Some(3), 10, 4);
    assert!(
        child == DesktopReapStep::Retry
            && running == DesktopReapStep::ObserveAgain
            && empty == DesktopReapStep::Complete
            && retry == DesktopReapStep::Retry
            && refused == DesktopReapStep::Refuse
    );
}

#[test]
fn desktop_descendant_target_contract() {
    let exact = desktop_descendant_target(7, 12, 7, 'R');
    let zombie = desktop_descendant_target(7, 12, 7, 'Z');
    let other = desktop_descendant_target(7, 12, 8, 'R');
    assert!(exact == Some(12) && zombie.is_none() && other.is_none());
}

#[test]
fn desktop_signal_error_contract() {
    let no_process = desktop_signal_error(-1, Some(3), 3);
    let denied = desktop_signal_error(-1, Some(4), 3);
    let success = desktop_signal_error(0, None, 3);
    assert!(!no_process && denied && !success);
}

#[test]
fn desktop_drop_target_contract() {
    let guarded = desktop_drop_target(true, Some(7));
    let group = desktop_drop_target(false, Some(7));
    let missing = desktop_drop_target(false, None);
    let large = desktop_drop_target(false, Some(u32::MAX));
    assert!(
        guarded == DesktopDropStep::CloseGuardian
            && group == DesktopDropStep::Signal(-7i32)
            && missing == DesktopDropStep::Release
            && large == DesktopDropStep::Release
    );
}

#[test]
fn desktop_cleanup_events_contract() {
    let watch = desktop_cleanup_events(false, 1, 2);
    let stopped = desktop_cleanup_events(true, 1, 2);
    assert!(watch == (Some(1u8), 2u8) && stopped == (None, 2u8));
}

#[test]
fn desktop_guardian_success_contract() {
    let clean = desktop_guardian_success(Some(0));
    let failed = desktop_guardian_success(Some(7));
    let signal = desktop_guardian_success(None);
    assert!(clean && !failed && !signal);
}

#[test]
fn desktop_retry_ready_contract() {
    let ready = desktop_retry_ready(DesktopRetryWake::Elapsed);
    let stopped = desktop_retry_ready(DesktopRetryWake::Stopped);
    assert!(ready && !stopped);
}
