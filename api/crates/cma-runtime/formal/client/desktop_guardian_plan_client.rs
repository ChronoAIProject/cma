use cma_runtime::desktop_guardian_plan::*;

use vstd::prelude::*;

verus! {

pub fn check_stat_offset() {
    let original = b"t) x) S 7".as_slice();
    let malformed = b"t)S".as_slice();
    proof { reveal_byteslit(b"t) x) S 7"); reveal_byteslit(b"t)S"); }
    assert(guardian_stat_delimiter(original@, 6));
    assert forall|end: int| 6 < end <= original@.len() implies !guardian_stat_delimiter(original@, end) by {}
    assert forall|end: int| 2 <= end <= malformed@.len() implies !guardian_stat_delimiter(malformed@, end) by {}
    let offset = guardian_stat_offset(original);
    let missing = guardian_stat_offset(malformed);
    assert(offset == Some(6usize) && missing.is_none()); // checks guardian_stat_offset_rule as guardian-stat-offset with desktop_guardian_plan_client::check_stat_offset in desktop_guardian_plan::guardian_stat_offset_contract
}

pub fn check_stat_fields() {
    let alive = guardian_stat_fields([Some("S"), Some("3"), Some("4"), Some("5"), None, None, None, None, None, None, None, None, None, None, None, None, None, None, None, Some("7")]);
    let dead = guardian_stat_fields([Some("x"), Some("3"), Some("4"), Some("5"), None, None, None, None, None, None, None, None, None, None, None, None, None, None, None, Some("7")]);
    assert((alive matches Some(row) && row.parent@ == "3"@ && row.group@ == "4"@ && row.session@ == "5"@ && row.start_ticks@ == "7"@) && dead.is_none()); // checks guardian_stat_fields_rule as guardian-stat-fields with desktop_guardian_plan_client::check_stat_fields in desktop_guardian_plan::guardian_stat_fields_contract
}

pub fn check_launcher() {
    let running = guardian_launcher::<u64, u64>(Ok(7), 1, 2);
    let refused = guardian_launcher::<u64, u64>(Err(9), 1, 2);
    assert(running == GuardianLauncher::Custody(7u64) && (refused matches GuardianLauncher::AnnounceUnavailable { error, events } && error == 9 && events@[0] == 1 && events@[1] == 2)); // checks guardian_launcher_rule as guardian-launcher with desktop_guardian_plan_client::check_launcher in desktop_guardian_plan::guardian_launcher_contract
}

pub fn check_wait() {
    let closed = guardian_wait::<u64, u64>(GuardianWake::ControlClosed);
    let exited = guardian_wait::<u64, u64>(GuardianWake::Launcher(Ok(7)));
    let error = guardian_wait::<u64, u64>(GuardianWake::Launcher(Err(9)));
    assert(closed == GuardianWait::StopLauncher && exited == GuardianWait::LauncherExited(7u64) && error == GuardianWait::Refuse(9u64)); // checks guardian_wait_rule as guardian-wait with desktop_guardian_plan_client::check_wait in desktop_guardian_plan::guardian_wait_contract
}

pub fn check_release() {
    let exited = guardian_release(true);
    let running = guardian_release(false);
    assert(exited == GuardianRelease::ReapDescendants && running == GuardianRelease::KillAndWaitThenReap); // checks guardian_release_rule as guardian-release with desktop_guardian_plan_client::check_release in desktop_guardian_plan::guardian_release_contract
}

pub fn check_terminal() {
    let both = guardian_terminal(Err(7u64), Err(9u64), 2);
    let notify = guardian_terminal(Ok(()), Err(9u64), 2);
    let done = guardian_terminal::<u64>(Ok(()), Ok(()), 2);
    assert(both == Err(7u64) && notify == Err(9u64) && done == Ok(2u8)); // checks guardian_terminal_rule as guardian-terminal with desktop_guardian_plan_client::check_terminal in desktop_guardian_plan::guardian_terminal_contract
}

pub fn check_report() {
    let effects = guardian_report(7);
    assert((effects@[0] matches GuardianReportEffect::Write(data) && data@[0] == 7) && effects@[1] is Flush); // checks guardian_report_rule as guardian-report with desktop_guardian_plan_client::check_report in desktop_guardian_plan::guardian_report_contract
}

pub fn check_directory() {
    let directory = guardian_directory("fixture");
    assert(directory.parent@ == "/tmp"@ && directory.prefix@ == "cma-desktop-"@ && directory.suffix@ == "fixture"@ && directory.mode == 448); // checks guardian_directory_rule as guardian-directory with desktop_guardian_plan_client::check_directory in desktop_guardian_plan::guardian_directory_contract
}

pub fn check_remove() {
    let targets = guardian_remove();
    assert((targets@[0] matches GuardianRemove::File(name) && name@ == "token-ready"@) && (targets@[1] matches GuardianRemove::File(name) && name@ == "display.sock"@) && (targets@[2] matches GuardianRemove::File(name) && name@ == "rfb.sock"@) && (targets@[3] matches GuardianRemove::File(name) && name@ == "omarchy-ready"@) && targets@[4] is Directory); // checks guardian_remove_rule as guardian-remove with desktop_guardian_plan_client::check_remove in desktop_guardian_plan::guardian_remove_contract
}

pub fn check_remove_error() {
    let missing = guardian_remove_error(Err((2, 7u64)), 2);
    let denied = guardian_remove_error(Err((13, 9u64)), 2);
    let removed = guardian_remove_error::<u64>(Ok(()), 2);
    assert(missing.is_none() && denied == Some(9u64) && removed.is_none()); // checks guardian_remove_error_rule as guardian-remove-error with desktop_guardian_plan_client::check_remove_error in desktop_guardian_plan::guardian_remove_error_contract
}

pub fn check_bind() {
    let running = guardian_bind::<u64, u64, u64>(Ok(Some(7)), 9);
    let closed = guardian_bind::<u64, u64, u64>(Ok(None), 9);
    let refused = guardian_bind::<u64, u64, u64>(Err(5), 9);
    assert(running == Ok(Some((7u64, 9u64))) && closed == Ok(None) && refused == Err(5u64)); // checks guardian_bind_rule as guardian-bind with desktop_guardian_plan_client::check_bind in desktop_guardian_plan::guardian_bind_contract
}

pub fn check_launch_options() {
    let options = guardian_launch_options(7u64, 9u64);
    assert(options.directory.0@ == "CMA_DESKTOP_GENERATION_DIR"@ && options.directory.1 == 7 && options.token_file.0@ == "CMA_DESKTOP_TOKEN_FILE"@ && options.token_file.1 == 9 && options.retain_after_drop); // checks guardian_launch_options_rule as guardian-launch-options with desktop_guardian_plan_client::check_launch_options in desktop_guardian_plan::guardian_launch_options_contract
}

pub fn check_timeout() {
    let complete = guardian_cleanup_result::<u64, u64>(Ok(Ok(())));
    let failed = guardian_cleanup_result::<u64, u64>(Ok(Err(7)));
    let timed_out = guardian_cleanup_result::<u64, u64>(Err(9));
    assert(complete.is_ok() && failed == Err(GuardianCleanupError::Reap(7u64)) && (timed_out matches Err(GuardianCleanupError::Deadline(detail)) && detail@ == "desktop descendants exceeded the cleanup deadline"@)); // checks guardian_cleanup_result_rule as guardian-timeout with desktop_guardian_plan_client::check_timeout in desktop_guardian_plan::guardian_cleanup_result_contract
}

pub fn check_command() {
    let command = guardian_command(7u64);
    assert(command.0 == 7 && command.1@ == "--desktop-generation-guardian"@); // checks guardian_command_rule as guardian-command with desktop_guardian_plan_client::check_command in desktop_guardian_plan::guardian_command_contract
}

pub fn check_control() {
    let closed = guardian_control_error::<u64, u64>(Ok(0));
    let refused = guardian_control_error::<u64, u64>(Err(9));
    assert(closed.is_none() && refused == Some(9u64)); // checks guardian_control_error_rule as guardian-control with desktop_guardian_plan_client::check_control in desktop_guardian_plan::guardian_control_error_contract
}

}
