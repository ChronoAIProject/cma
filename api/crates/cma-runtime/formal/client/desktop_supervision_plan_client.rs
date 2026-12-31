use cma_runtime::desktop_lifecycle::{DesktopEnd, DesktopLaunchOwner};
use cma_runtime::desktop_supervision_plan::*;

use vstd::prelude::*;

verus! {

pub fn check_start() {
    let observe = supervised_start(&DesktopLaunchOwner::<u64>::Starting, None);
    let ready = supervised_start(&DesktopLaunchOwner::<u64>::Starting, Some(false));
    let stopped = supervised_start(&DesktopLaunchOwner::<u64>::Starting, Some(true));
    let running = supervised_start(&DesktopLaunchOwner::Running(7u64), None);
    assert(observe == SupervisedStart::ObserveShutdown && ready == SupervisedStart::Start && stopped == SupervisedStart::Ignore && running == SupervisedStart::Ignore); // checks supervised_start_rule as supervision-start with desktop_supervision_plan_client::check_start in desktop_supervision_plan::supervised_start_contract
}

pub fn check_initial() {
    let launch = supervised_initial_gate(false, 7u64);
    let cancelled = supervised_initial_gate(true, 9u64);
    assert(launch == Some(7u64) && cancelled.is_none()); // checks supervised_initial_gate_rule as supervision-initial with desktop_supervision_plan_client::check_initial in desktop_supervision_plan::supervised_initial_gate_contract
}

pub fn check_shutdown() {
    let starting = supervised_shutdown(&DesktopLaunchOwner::<u64>::Starting);
    let running = supervised_shutdown(&DesktopLaunchOwner::Running(7u64));
    assert(starting == SupervisedShutdownStep::Stop && running == SupervisedShutdownStep::Join); // checks supervised_shutdown_rule as supervision-shutdown with desktop_supervision_plan_client::check_shutdown in desktop_supervision_plan::supervised_shutdown_contract
}

pub fn check_cleanup() {
    let fenced = supervised_cleanup_result(DesktopEnd::Uncertain(7u64), Err(9u64), Some(3u64));
    let cancelled = supervised_cleanup_result(DesktopEnd::<u64>::Shutdown, Ok(()), None::<u64>);
    let exited = supervised_cleanup_result(DesktopEnd::<u64>::Exit, Ok(()), Some(7u64));
    let timed_out = supervised_cleanup_result(DesktopEnd::<u64>::StartupTimeout, Ok(()), Some(9u64));
    assert(fenced == SupervisedCleanup::Fence(9u64) && cancelled == SupervisedCleanup::Done && exited == SupervisedCleanup::Exited(Some(7u64)) && timed_out == SupervisedCleanup::TimedOut(Some(9u64))); // checks supervised_cleanup_result_rule as supervision-cleanup with desktop_supervision_plan_client::check_cleanup in desktop_supervision_plan::supervised_cleanup_result_contract
}

pub fn check_budget() {
    let retry = supervised_retry_budget(Some(7u64));
    let exhausted = supervised_retry_budget(None::<u64>);
    assert(retry == SupervisedRetry::Delay(7u64) && exhausted == SupervisedRetry::Exhausted); // checks supervised_retry_budget_rule as supervision-budget with desktop_supervision_plan_client::check_budget in desktop_supervision_plan::supervised_retry_budget_contract
}

pub fn check_probe() {
    let done = supervised_probe::<u64, u64>(Ok(7));
    let refused = supervised_probe::<u64, u64>(Err(9));
    assert(done == SupervisedProbe::ConfirmDeadline(7u64) && refused == SupervisedProbe::Wait(100)); // checks supervised_probe_rule as supervision-probe with desktop_supervision_plan_client::check_probe in desktop_supervision_plan::supervised_probe_contract
}

pub fn check_retain() {
    let ready = supervised_retention::<u64, u64, u64>(Ok(7), Some(9));
    let stopped = supervised_retention::<u64, u64, u64>(Err(DesktopEnd::Shutdown), Some(8));
    assert(ready.retained == Some(9u64) && ready.result == Ok(7u64) && stopped.retained == Some(8u64) && stopped.result == Err(DesktopEnd::Shutdown)); // checks supervised_retention_rule as supervision-retain with desktop_supervision_plan_client::check_retain in desktop_supervision_plan::supervised_retention_contract
}

pub fn check_refusal() {
    let exited = supervised_startup_refusal(&DesktopEnd::<u64>::Exit);
    let timeout = supervised_startup_refusal(&DesktopEnd::<u64>::StartupTimeout);
    let stopped = supervised_startup_refusal(&DesktopEnd::<u64>::Shutdown);
    assert((exited matches Some(label) && label@ == "launcher_exit"@) && (timeout matches Some(label) && label@ == "deadline"@) && stopped.is_none()); // checks supervised_startup_refusal_rule as supervision-refusal with desktop_supervision_plan_client::check_refusal in desktop_supervision_plan::supervised_startup_refusal_contract
}

pub fn check_first() {
    let first = supervised_first_generation(0);
    let replacement = supervised_first_generation(1);
    assert(first && !replacement); // checks supervised_first_generation_rule as supervision-first with desktop_supervision_plan_client::check_first in desktop_supervision_plan::supervised_first_generation_contract
}

pub fn check_publish() {
    let notify = supervised_publication(7u64, Some(9u64));
    let quiet = supervised_publication(8u64, None::<u64>);
    assert(notify@[0] == SupervisedPublication::Show(7u64) && notify@[1] == SupervisedPublication::Confirm(9u64) && quiet@[0] == SupervisedPublication::Show(8u64) && quiet@[1] is Complete); // checks supervised_publication_rule as supervision-publish with desktop_supervision_plan_client::check_publish in desktop_supervision_plan::supervised_publication_contract
}

pub fn check_startup_wake() {
    let shutdown = supervised_startup_wake::<u64, u64>(SupervisedStartupWake::Shutdown);
    let refused = supervised_startup_wake::<u64, u64>(SupervisedStartupWake::Launcher(Err(9)));
    let deadline = supervised_startup_wake::<u64, u64>(SupervisedStartupWake::Deadline);
    let ready = supervised_startup_wake::<u64, u64>(SupervisedStartupWake::Ready(Ok(7)));
    assert(shutdown == Err(DesktopEnd::Shutdown) && refused == Err(DesktopEnd::Uncertain(9u64)) && deadline == Err(DesktopEnd::StartupTimeout) && ready == Ok(7u64)); // checks supervised_startup_wake_rule as supervision-startup-wake with desktop_supervision_plan_client::check_startup_wake in desktop_supervision_plan::supervised_startup_wake_contract
}

pub fn check_active_wake() {
    let shutdown = supervised_active_wake::<u64>(SupervisedActiveWake::Shutdown);
    let exited = supervised_active_wake::<u64>(SupervisedActiveWake::Launcher(Ok(())));
    let uncertain = supervised_active_wake::<u64>(SupervisedActiveWake::Launcher(Err(9)));
    assert(shutdown == DesktopEnd::Shutdown && exited == DesktopEnd::Exit && uncertain == DesktopEnd::Uncertain(9u64)); // checks supervised_active_wake_rule as supervision-active-wake with desktop_supervision_plan_client::check_active_wake in desktop_supervision_plan::supervised_active_wake_contract
}

pub fn check_retry_wait() {
    let waiting = supervised_retry_wait(false);
    let closing = supervised_retry_wait(true);
    assert(waiting && !closing); // checks supervised_retry_wait_rule as supervision-retry-wait with desktop_supervision_plan_client::check_retry_wait in desktop_supervision_plan::supervised_retry_wait_contract
}

pub fn check_deadline() {
    let before = supervised_probe_deadline(Some(1));
    let exactly = supervised_probe_deadline(Some(0));
    let after = supervised_probe_deadline(None);
    assert(before && !exactly && !after); // checks supervised_probe_deadline_rule as supervision-deadline with desktop_supervision_plan_client::check_deadline in desktop_supervision_plan::supervised_probe_deadline_contract
}

pub fn check_fence() {
    let effects = supervised_fence_effects(7u64);
    assert(effects@[0] is MarkFailed && effects@[1] == SupervisedFenceEffect::Report(7u64) && effects@[2] is Fence && effects@[3] is AwaitShutdown); // checks supervised_fence_effects_rule as supervision-fence with desktop_supervision_plan_client::check_fence in desktop_supervision_plan::supervised_fence_effects_contract
}

}
