use cma_runtime::desktop_legacy_plan::*;

use vstd::prelude::*;

verus! {

pub fn check_command() {
    let launch = desktop_legacy_command();
    assert(launch.executable@ == "/usr/local/bin/cma-desktop-session"@ && launch.remove@[0]@ == "CMA_DESKTOP_GENERATION_DIR"@ && launch.remove@[1]@ == "CMA_DESKTOP_TOKEN_FILE"@ && launch.kill_on_drop); // checks desktop_legacy_command_rule as legacy-command with desktop_legacy_plan_client::check_command in desktop_legacy_plan::desktop_legacy_command_contract
}

pub fn check_token_label() {
    let binding = desktop_spawn_token("fixture");
    assert(binding.0@ == "CMA_DESKTOP_TOKEN"@ && binding.1@ == "fixture"@); // checks desktop_spawn_token_rule as legacy-token-label with desktop_legacy_plan_client::check_token_label in desktop_legacy_plan::desktop_spawn_token_contract
}

pub fn check_permit() {
    let claimed = desktop_spawn_permit(Some(7u64), false);
    let closed = desktop_spawn_permit(None::<u64>, true);
    assert(claimed == Some((7u64, false)) && closed.is_none()); // checks desktop_spawn_permit_rule as legacy-permit with desktop_legacy_plan_client::check_permit in desktop_legacy_plan::desktop_spawn_permit_contract
}

pub fn check_watch() {
    let absent = desktop_observed_invalidation::<u64>(None);
    let unchanged = desktop_observed_invalidation::<u64>(Some(Ok(false)));
    let closed = desktop_observed_invalidation(Some(Err(7u64)));
    assert(absent.is_none() && unchanged == Some(Ok(false)) && closed == Some(Err(()))); // checks desktop_observed_invalidation_rule as legacy-watch with desktop_legacy_plan_client::check_watch in desktop_legacy_plan::desktop_observed_invalidation_contract
}

pub fn check_probe() {
    let exited = legacy_probe_step(true, None, None);
    let unprobed = legacy_probe_step(false, None, None);
    let retry = legacy_probe_step(false, Some(false), None);
    let confirm = legacy_probe_step(false, Some(true), None);
    let dead = legacy_probe_step(false, Some(true), Some(true));
    let ready = legacy_probe_step(false, Some(true), Some(false));
    assert(exited == LegacyProbe::Exited && unprobed == LegacyProbe::Connect && retry == LegacyProbe::Wait(100) && confirm == LegacyProbe::Confirm && dead == LegacyProbe::Exited && ready == LegacyProbe::Ready); // checks legacy_probe_step_rule as legacy-probe with desktop_legacy_plan_client::check_probe in desktop_legacy_plan::legacy_probe_step_contract
}

pub fn check_token_choice() {
    let live = legacy_ready_token(Some(7u64), Some(9u64));
    let fixture = legacy_ready_token(None, Some(9u64));
    let missing = legacy_ready_token(None::<u64>, None);
    assert(live == Some(7u64) && fixture == Some(9u64) && missing.is_none()); // checks legacy_ready_token_rule as legacy-token-choice with desktop_legacy_plan_client::check_token_choice in desktop_legacy_plan::legacy_ready_token_contract
}

pub fn check_startup() {
    let ready = legacy_startup_action(LegacyStartup::Ready);
    let exited = legacy_startup_action(LegacyStartup::Exited);
    let deadline = legacy_startup_action(LegacyStartup::Timeout);
    let shutdown = legacy_startup_action(LegacyStartup::Shutdown);
    assert(ready == LegacyStartupAction::Publish && exited == LegacyStartupAction::ReportExit && deadline == LegacyStartupAction::ReportTimeout && shutdown == LegacyStartupAction::EndQuietly); // checks legacy_startup_action_rule as legacy-startup with desktop_legacy_plan_client::check_startup in desktop_legacy_plan::legacy_startup_action_contract
}

pub fn check_release() {
    let failed = legacy_release_effects(true);
    let cancelled = legacy_release_effects(false);
    assert(failed@[0] is Fail && failed@[1] is Release && cancelled@[0] is Release && cancelled@[1] is Finish); // checks legacy_release_effects_rule as legacy-release with desktop_legacy_plan_client::check_release in desktop_legacy_plan::legacy_release_effects_contract
}

pub fn check_end() {
    let shutdown = legacy_end_report(LegacyEnd::Shutdown);
    let exited = legacy_end_report(LegacyEnd::Exited);
    assert(!shutdown && exited); // checks legacy_end_report_rule as legacy-end with desktop_legacy_plan_client::check_end in desktop_legacy_plan::legacy_end_report_contract
}

pub fn check_signal() {
    let effects = desktop_shutdown_effects();
    assert(effects@[0] is CloseLaunch && effects@[1] == DesktopShutdownEffect::SetShutdown(true)); // checks desktop_shutdown_effects_rule as legacy-signal with desktop_legacy_plan_client::check_signal in desktop_legacy_plan::desktop_shutdown_effects_contract
}

pub fn check_poll() {
    let live = legacy_exit_poll(true);
    let unwatched = legacy_exit_poll(false);
    assert(live == Some(50u64) && unwatched.is_none()); // checks legacy_exit_poll_rule as legacy-poll with desktop_legacy_plan_client::check_poll in desktop_legacy_plan::legacy_exit_poll_contract
}

pub fn check_join() {
    let joined = desktop_join_error::<u64, u64>(Ok(7));
    let failed = desktop_join_error::<u64, u64>(Err(9));
    assert(joined.is_none() && failed == Some(9u64)); // checks desktop_join_error_rule as legacy-join with desktop_legacy_plan_client::check_join in desktop_legacy_plan::desktop_join_error_contract
}

pub fn check_unsupported() {
    let detail = desktop_guardian_unavailable();
    assert(detail@ == "desktop supervision requires Linux child custody"@); // checks desktop_guardian_unavailable_rule as legacy-unsupported with desktop_legacy_plan_client::check_unsupported in desktop_legacy_plan::desktop_guardian_unavailable_contract
}

pub fn check_bind_watch() {
    let bound = desktop_invalidation_binding(7u64, 9u64);
    assert(bound == (7u64, Some(9u64))); // checks desktop_invalidation_binding_rule as legacy-bind-watch with desktop_legacy_plan_client::check_bind_watch in desktop_legacy_plan::desktop_invalidation_binding_contract
}

pub fn check_initial() {
    let default = legacy_initial(Some(7u64), None::<u64>);
    let installed = legacy_initial(None::<u64>, Some(9u64));
    assert(default.config == Some(7u64) && default.process.is_none() && !default.shutdown && installed.config.is_none() && installed.process == Some(9u64) && !installed.shutdown); // checks legacy_initial_rule as legacy-initial with desktop_legacy_plan_client::check_initial in desktop_legacy_plan::legacy_initial_contract
}

}
