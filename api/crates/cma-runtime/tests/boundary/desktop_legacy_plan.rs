use cma_runtime::desktop_legacy_plan::*;

#[test]
fn desktop_legacy_command_contract() {
    let launch = desktop_legacy_command();
    assert!(
        launch
            == LegacyLaunch {
                executable: "/usr/local/bin/cma-desktop-session",
                remove: ["CMA_DESKTOP_GENERATION_DIR", "CMA_DESKTOP_TOKEN_FILE"],
                kill_on_drop: true
            }
    );
}

#[test]
fn desktop_spawn_token_contract() {
    let binding = desktop_spawn_token("fixture");
    assert!(binding == ("CMA_DESKTOP_TOKEN", "fixture"));
}

#[test]
fn desktop_spawn_permit_contract() {
    let claimed = desktop_spawn_permit(Some(7u64), false);
    let closed = desktop_spawn_permit(None::<u64>, true);
    assert!(claimed == Some((7u64, false)) && closed.is_none());
}

#[test]
fn desktop_observed_invalidation_contract() {
    let absent = desktop_observed_invalidation::<u64>(None);
    let unchanged = desktop_observed_invalidation::<u64>(Some(Ok(false)));
    let closed = desktop_observed_invalidation(Some(Err(7u64)));
    assert!(absent.is_none() && unchanged == Some(Ok(false)) && closed == Some(Err(())));
}

#[test]
fn legacy_probe_step_contract() {
    let exited = legacy_probe_step(true, None, None);
    let unprobed = legacy_probe_step(false, None, None);
    let retry = legacy_probe_step(false, Some(false), None);
    let confirm = legacy_probe_step(false, Some(true), None);
    let dead = legacy_probe_step(false, Some(true), Some(true));
    let ready = legacy_probe_step(false, Some(true), Some(false));
    assert!(
        exited == LegacyProbe::Exited
            && unprobed == LegacyProbe::Connect
            && retry == LegacyProbe::Wait(100)
            && confirm == LegacyProbe::Confirm
            && dead == LegacyProbe::Exited
            && ready == LegacyProbe::Ready
    );
}

#[test]
fn legacy_ready_token_contract() {
    let live = legacy_ready_token(Some(7u64), Some(9u64));
    let fixture = legacy_ready_token(None, Some(9u64));
    let missing = legacy_ready_token(None::<u64>, None);
    assert!(live == Some(7u64) && fixture == Some(9u64) && missing.is_none());
}

#[test]
fn legacy_startup_action_contract() {
    let ready = legacy_startup_action(LegacyStartup::Ready);
    let exited = legacy_startup_action(LegacyStartup::Exited);
    let deadline = legacy_startup_action(LegacyStartup::Timeout);
    let shutdown = legacy_startup_action(LegacyStartup::Shutdown);
    assert!(
        ready == LegacyStartupAction::Publish
            && exited == LegacyStartupAction::ReportExit
            && deadline == LegacyStartupAction::ReportTimeout
            && shutdown == LegacyStartupAction::EndQuietly
    );
}

#[test]
fn legacy_release_effects_contract() {
    let failed = legacy_release_effects(true);
    let cancelled = legacy_release_effects(false);
    assert!(
        failed == [LegacyReleaseEffect::Fail, LegacyReleaseEffect::Release]
            && cancelled == [LegacyReleaseEffect::Release, LegacyReleaseEffect::Finish]
    );
}

#[test]
fn legacy_end_report_contract() {
    let shutdown = legacy_end_report(LegacyEnd::Shutdown);
    let exited = legacy_end_report(LegacyEnd::Exited);
    assert!(!shutdown && exited);
}

#[test]
fn desktop_shutdown_effects_contract() {
    let effects = desktop_shutdown_effects();
    assert!(
        effects
            == [
                DesktopShutdownEffect::CloseLaunch,
                DesktopShutdownEffect::SetShutdown(true)
            ]
    );
}

#[test]
fn legacy_exit_poll_contract() {
    let live = legacy_exit_poll(true);
    let unwatched = legacy_exit_poll(false);
    assert!(live == Some(50u64) && unwatched.is_none());
}

#[test]
fn desktop_join_error_contract() {
    let joined = desktop_join_error::<u64, u64>(Ok(7));
    let failed = desktop_join_error::<u64, u64>(Err(9));
    assert!(joined.is_none() && failed == Some(9u64));
}

#[test]
fn desktop_guardian_unavailable_contract() {
    let detail = desktop_guardian_unavailable();
    assert!(detail == "desktop supervision requires Linux child custody");
}

#[test]
fn desktop_invalidation_binding_contract() {
    let bound = desktop_invalidation_binding(7u64, 9u64);
    assert!(bound == (7u64, Some(9u64)));
}

#[test]
fn legacy_initial_contract() {
    let default = legacy_initial(Some(7u64), None::<u64>);
    let installed = legacy_initial(None::<u64>, Some(9u64));
    assert!(
        default.config == Some(7u64)
            && default.process.is_none()
            && !default.shutdown
            && installed.config.is_none()
            && installed.process == Some(9u64)
            && !installed.shutdown
    );
}
