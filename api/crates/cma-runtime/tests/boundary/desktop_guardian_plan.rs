use cma_runtime::desktop_guardian_plan::*;

#[test]
fn guardian_stat_offset_contract() {
    let offset = guardian_stat_offset(b"t) x) S 7");
    let missing = guardian_stat_offset(b"t)S");
    assert!(offset == Some(6usize) && missing.is_none());
}

#[test]
fn guardian_stat_fields_contract() {
    let alive = guardian_stat_fields([
        Some("S"),
        Some("3"),
        Some("4"),
        Some("5"),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        Some("7"),
    ]);
    let dead = guardian_stat_fields([
        Some("x"),
        Some("3"),
        Some("4"),
        Some("5"),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        Some("7"),
    ]);
    assert!(
        alive
            == Some(GuardianStatFields {
                parent: "3",
                group: "4",
                session: "5",
                start_ticks: "7"
            })
            && dead.is_none()
    );
}

#[test]
fn guardian_launcher_contract() {
    let running = guardian_launcher::<u64, u64>(Ok(7), 1, 2);
    let refused = guardian_launcher::<u64, u64>(Err(9), 1, 2);
    assert!(
        running == GuardianLauncher::Custody(7u64)
            && refused
                == GuardianLauncher::AnnounceUnavailable {
                    error: 9u64,
                    events: [1, 2]
                }
    );
}

#[test]
fn guardian_wait_contract() {
    let closed = guardian_wait::<u64, u64>(GuardianWake::ControlClosed);
    let exited = guardian_wait::<u64, u64>(GuardianWake::Launcher(Ok(7)));
    let error = guardian_wait::<u64, u64>(GuardianWake::Launcher(Err(9)));
    assert!(
        closed == GuardianWait::StopLauncher
            && exited == GuardianWait::LauncherExited(7u64)
            && error == GuardianWait::Refuse(9u64)
    );
}

#[test]
fn guardian_release_contract() {
    let exited = guardian_release(true);
    let running = guardian_release(false);
    assert!(
        exited == GuardianRelease::ReapDescendants
            && running == GuardianRelease::KillAndWaitThenReap
    );
}

#[test]
fn guardian_terminal_contract() {
    let both = guardian_terminal(Err(7u64), Err(9u64), 2);
    let notify = guardian_terminal(Ok(()), Err(9u64), 2);
    let done = guardian_terminal::<u64>(Ok(()), Ok(()), 2);
    assert!(both == Err(7u64) && notify == Err(9u64) && done == Ok(2u8));
}

#[test]
fn guardian_report_contract() {
    let effects = guardian_report(7);
    assert!(
        effects
            == [
                GuardianReportEffect::Write([7]),
                GuardianReportEffect::Flush
            ]
    );
}

#[test]
fn guardian_directory_contract() {
    let directory = guardian_directory("fixture");
    assert!(
        directory
            == GuardianDirectory {
                parent: "/tmp",
                prefix: "cma-desktop-",
                suffix: "fixture",
                mode: 0o700
            }
    );
}

#[test]
fn guardian_remove_contract() {
    let targets = guardian_remove();
    assert!(
        targets
            == [
                GuardianRemove::File("token-ready"),
                GuardianRemove::File("display.sock"),
                GuardianRemove::File("rfb.sock"),
                GuardianRemove::File("omarchy-ready"),
                GuardianRemove::Directory
            ]
    );
}

#[test]
fn guardian_remove_error_contract() {
    let missing = guardian_remove_error(Err((2, 7u64)), 2);
    let denied = guardian_remove_error(Err((13, 9u64)), 2);
    let removed = guardian_remove_error::<u64>(Ok(()), 2);
    assert!(missing.is_none() && denied == Some(9u64) && removed.is_none());
}

#[test]
fn guardian_bind_contract() {
    let running = guardian_bind::<u64, u64, u64>(Ok(Some(7)), 9);
    let closed = guardian_bind::<u64, u64, u64>(Ok(None), 9);
    let refused = guardian_bind::<u64, u64, u64>(Err(5), 9);
    assert!(running == Ok(Some((7u64, 9u64))) && closed == Ok(None) && refused == Err(5u64));
}

#[test]
fn guardian_launch_options_contract() {
    let options = guardian_launch_options(7u64, 9u64);
    assert!(
        options
            == GuardedLaunchOptions {
                directory: ("CMA_DESKTOP_GENERATION_DIR", 7u64),
                token_file: ("CMA_DESKTOP_TOKEN_FILE", 9u64),
                retain_after_drop: true
            }
    );
}

#[test]
fn guardian_cleanup_result_contract() {
    let complete = guardian_cleanup_result::<u64, u64>(Ok(Ok(())));
    let failed = guardian_cleanup_result::<u64, u64>(Ok(Err(7)));
    let timed_out = guardian_cleanup_result::<u64, u64>(Err(9));
    assert!(
        complete.is_ok()
            && failed == Err(GuardianCleanupError::Reap(7u64))
            && timed_out
                == Err(GuardianCleanupError::Deadline(
                    "desktop descendants exceeded the cleanup deadline"
                ))
    );
}

#[test]
fn guardian_command_contract() {
    let command = guardian_command(7u64);
    assert!(command == (7u64, "--desktop-generation-guardian"));
}

#[test]
fn guardian_control_error_contract() {
    let closed = guardian_control_error::<u64, u64>(Ok(0));
    let refused = guardian_control_error::<u64, u64>(Err(9));
    assert!(closed.is_none() && refused == Some(9u64));
}
