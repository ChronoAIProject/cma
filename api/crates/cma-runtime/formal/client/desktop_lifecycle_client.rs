use cma_runtime::desktop_lifecycle::*;

use vstd::prelude::*;

verus! {

pub fn check_observed() {
    let exit = desktop_end_observed::<u64>(Ok(()));
    let bad = desktop_end_observed(Err(7u64));
    assert(exit == DesktopEnd::Exit && bad == DesktopEnd::Uncertain(7u64)); // checks desktop_end_observed_rule as lifecycle-observed with desktop_lifecycle_client::check_observed in desktop_lifecycle::desktop_end_observed_contract
}

pub fn check_restart_budget() {
    let exit = desktop_restart_failure(&DesktopEnd::<u64>::Exit);
    let timeout = desktop_restart_failure(&DesktopEnd::<u64>::StartupTimeout);
    let stop = desktop_restart_failure(&DesktopEnd::<u64>::Shutdown);
    let uncertain = desktop_restart_failure(&DesktopEnd::Uncertain(7u64));
    assert(exit && timeout && !stop && !uncertain); // checks desktop_restart_failure_rule as lifecycle-restart-budget with desktop_lifecycle_client::check_restart_budget in desktop_lifecycle::desktop_restart_failure_contract
}

pub fn check_restart_status() {
    let retry = desktop_restart_visibility(&DesktopEnd::<u64>::Exit, &Some(17u64));
    let exhausted = desktop_restart_visibility(&DesktopEnd::<u64>::Exit, &None::<u64>);
    let stop = desktop_restart_visibility(&DesktopEnd::<u64>::Shutdown, &None::<u64>);
    assert(retry && !exhausted && stop); // checks desktop_restart_visibility_rule as lifecycle-restart-status with desktop_lifecycle_client::check_restart_status in desktop_lifecycle::desktop_restart_visibility_contract
}

pub fn check_cleanup() {
    let exited = DesktopEnd::<u64>::Exit;
    let timeout = DesktopEnd::<u64>::StartupTimeout;
    let error = DesktopEnd::Uncertain(7u64);
    let direct = desktop_cleanup(&exited);
    let observed = desktop_cleanup(&timeout);
    let fenced = desktop_cleanup(&error);
    assert(direct == DesktopCleanup::ConfirmReaped { wait_for_stop: false } && observed == DesktopCleanup::ConfirmReaped { wait_for_stop: true } && fenced == DesktopCleanup::Fence(&7u64)); // checks desktop_cleanup_rule as lifecycle-cleanup with desktop_lifecycle_client::check_cleanup in desktop_lifecycle::desktop_cleanup_contract
}

pub fn check_launch_result() {
    let started = desktop_start_outcome::<u64, u64>(Ok(Some(7)));
    let stopped = desktop_start_outcome::<u64, u64>(Ok(None));
    let failed = desktop_start_outcome::<u64, u64>(Err(9));
    assert(started == DesktopStartOutcome::Started(7u64) && stopped == DesktopStartOutcome::Stopped && failed == DesktopStartOutcome::Failed(9u64)); // checks desktop_start_outcome_rule as lifecycle-launch-result with desktop_lifecycle_client::check_launch_result in desktop_lifecycle::desktop_start_outcome_contract
}

pub fn check_launch_owner() {
    let launch = desktop_launch_owner(&DesktopLaunchOwner::<u64>::Starting);
    let busy = desktop_launch_owner(&DesktopLaunchOwner::Running(17u64));
    let stopped = desktop_launch_owner(&DesktopLaunchOwner::<u64>::Stopped);
    assert(launch && !busy && !stopped); // checks desktop_launch_owner_rule as lifecycle-launch-owner with desktop_lifecycle_client::check_launch_owner in desktop_lifecycle::desktop_launch_owner_contract
}

pub fn check_ready_deadline() {
    let ready = desktop_ready_deadline(7u64, Some(1));
    let expired = desktop_ready_deadline(7u64, Some(0));
    let absent = desktop_ready_deadline(7u64, None);
    assert(ready == Some(7u64) && expired.is_none() && absent.is_none()); // checks desktop_ready_deadline_rule as lifecycle-ready-deadline with desktop_lifecycle_client::check_ready_deadline in desktop_lifecycle::desktop_ready_deadline_contract
}

pub fn check_publish() {
    let ready = desktop_publish_generation(false);
    let stopped = desktop_publish_generation(true);
    assert(ready && !stopped); // checks desktop_publish_generation_rule as lifecycle-publish with desktop_lifecycle_client::check_publish in desktop_lifecycle::desktop_publish_generation_contract
}

pub fn check_reap() {
    let child = desktop_reap_step(7, None, 10, 4);
    let running = desktop_reap_step(0, None, 10, 4);
    let empty = desktop_reap_step(-1, Some(10), 10, 4);
    let retry = desktop_reap_step(-1, Some(4), 10, 4);
    let refused = desktop_reap_step(-1, Some(3), 10, 4);
    assert(child == DesktopReapStep::Retry && running == DesktopReapStep::ObserveAgain && empty == DesktopReapStep::Complete && retry == DesktopReapStep::Retry && refused == DesktopReapStep::Refuse); // checks desktop_reap_step_rule as lifecycle-reap with desktop_lifecycle_client::check_reap in desktop_lifecycle::desktop_reap_step_contract
}

pub fn check_descendant() {
    let exact = desktop_descendant_target(7, 12, 7, 'R');
    let zombie = desktop_descendant_target(7, 12, 7, 'Z');
    let other = desktop_descendant_target(7, 12, 8, 'R');
    assert(exact == Some(12) && zombie.is_none() && other.is_none()); // checks desktop_descendant_rule as lifecycle-descendant with desktop_lifecycle_client::check_descendant in desktop_lifecycle::desktop_descendant_target_contract
}

pub fn check_signal_error() {
    let no_process = desktop_signal_error(-1, Some(3), 3);
    let denied = desktop_signal_error(-1, Some(4), 3);
    let success = desktop_signal_error(0, None, 3);
    assert(!no_process && denied && !success); // checks desktop_signal_error_rule as lifecycle-signal-error with desktop_lifecycle_client::check_signal_error in desktop_lifecycle::desktop_signal_error_contract
}

pub fn check_drop_target() {
    let guarded = desktop_drop_target(true, Some(7));
    let group = desktop_drop_target(false, Some(7));
    let missing = desktop_drop_target(false, None);
    let large = desktop_drop_target(false, Some(u32::MAX));
    assert(guarded == DesktopDropStep::CloseGuardian && group == DesktopDropStep::Signal(-7i32) && missing == DesktopDropStep::Release && large == DesktopDropStep::Release); // checks desktop_drop_target_rule as lifecycle-drop-target with desktop_lifecycle_client::check_drop_target in desktop_lifecycle::desktop_drop_target_contract
}

pub fn check_cleanup_events() {
    let watch = desktop_cleanup_events(false, 1, 2);
    let stopped = desktop_cleanup_events(true, 1, 2);
    assert(watch == (Some(1u8), 2u8) && stopped == (None, 2u8)); // checks desktop_cleanup_events_rule as lifecycle-cleanup-events with desktop_lifecycle_client::check_cleanup_events in desktop_lifecycle::desktop_cleanup_events_contract
}

pub fn check_exit_status() {
    let clean = desktop_guardian_success(Some(0));
    let failed = desktop_guardian_success(Some(7));
    let signal = desktop_guardian_success(None);
    assert(clean && !failed && !signal); // checks desktop_guardian_success_rule as lifecycle-exit-status with desktop_lifecycle_client::check_exit_status in desktop_lifecycle::desktop_guardian_success_contract
}

pub fn check_retry_wake() {
    let ready = desktop_retry_ready(DesktopRetryWake::Elapsed);
    let stopped = desktop_retry_ready(DesktopRetryWake::Stopped);
    assert(ready && !stopped); // checks desktop_retry_ready_rule as lifecycle-retry-wake with desktop_lifecycle_client::check_retry_wake in desktop_lifecycle::desktop_retry_ready_contract
}

}
