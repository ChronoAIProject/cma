use crate::desktop_process_identity::desktop_process_state_rule;

verus! {

pub open spec fn guardian_stat_delimiter(stat: Seq<u8>, end: int) -> bool {
    2 <= end <= stat.len() && stat[end - 2] == b')' && stat[end - 1] == b' '
}

pub open spec fn guardian_stat_offset_rule(stat: &[u8], offset: Option<usize>) -> bool {
    &&& offset matches Some(end) ==> guardian_stat_delimiter(stat@, end as int)
    &&& forall|end: int| 2 <= end <= stat@.len() && (offset is None || offset->Some_0 < end)
        ==> !#[trigger] guardian_stat_delimiter(stat@, end)
}

pub open spec fn guardian_stat_fields_rule(fields: [Option<&str>; 20], selected: Option<GuardianStatFields<'_>>) -> bool {
    let live = fields@[0] matches Some(state) && desktop_process_state_rule(state, true);
    &&& (selected is Some) <==> (live && fields@[1] is Some && fields@[2] is Some && fields@[3] is Some && fields@[19] is Some)
    &&& selected matches Some(row) ==> {
        &&& fields@[1]->Some_0@ == row.parent@
        &&& fields@[2]->Some_0@ == row.group@
        &&& fields@[3]->Some_0@ == row.session@
        &&& fields@[19]->Some_0@ == row.start_ticks@
    }
}

pub open spec fn guardian_launcher_rule<T, E>(observed: Result<T, E>, stopped: u8, reaped: u8, launcher: GuardianLauncher<T, E>) -> bool {
    &&& launcher matches GuardianLauncher::Custody(child) ==> observed == Ok(child)
    &&& launcher matches GuardianLauncher::AnnounceUnavailable { error, events } ==> observed == Err(error) && events@[0] == stopped && events@[1] == reaped
}

pub open spec fn guardian_wait_rule<T, E>(wake: GuardianWake<T, E>, next: GuardianWait<T, E>) -> bool {
    &&& (next is StopLauncher) <==> wake is ControlClosed
    &&& next matches GuardianWait::LauncherExited(status) ==> wake matches GuardianWake::Launcher(result) && result == Ok(status)
    &&& next matches GuardianWait::Refuse(error) ==> wake matches GuardianWake::Launcher(result) && result == Err(error)
}

pub open spec fn guardian_release_rule(exited: bool, plan: GuardianRelease) -> bool {
    (plan is ReapDescendants) <==> exited
}

pub open spec fn guardian_terminal_rule<E>(cleanup: Result<(), E>, notification: Result<(), E>, reaped: u8, complete: Result<u8, E>) -> bool {
    &&& (complete is Ok) <==> (cleanup is Ok && notification is Ok)
    &&& complete matches Ok(event) ==> event == reaped
    &&& complete matches Err(error) ==> {
        &&& cleanup matches Err(first) ==> error == first
        &&& cleanup is Ok ==> notification == Err(error)
    }
}

pub open spec fn guardian_report_rule(event: u8, effects: [GuardianReportEffect; 2]) -> bool {
    &&& effects@[0] matches GuardianReportEffect::Write(bytes) && bytes@[0] == event
    &&& effects@[1] is Flush
}

pub open spec fn guardian_directory_rule(suffix: &str, directory: GuardianDirectory<'_>) -> bool {
    &&& directory.parent@ == "/tmp"@
    &&& directory.prefix@ == "cma-desktop-"@
    &&& directory.suffix@ == suffix@
    &&& directory.mode == 448
}

pub open spec fn guardian_remove_rule(targets: [GuardianRemove; 5]) -> bool {
    &&& targets@[0] matches GuardianRemove::File(name) && name@ == "token-ready"@
    &&& targets@[1] matches GuardianRemove::File(name) && name@ == "display.sock"@
    &&& targets@[2] matches GuardianRemove::File(name) && name@ == "rfb.sock"@
    &&& targets@[3] matches GuardianRemove::File(name) && name@ == "omarchy-ready"@
    &&& targets@[4] is Directory
}

pub open spec fn guardian_remove_error_rule<E>(observed: Result<(), (u32, E)>, missing: u32, report: Option<E>) -> bool {
    &&& (report is Some) <==> (observed matches Err((kind, error)) && kind != missing)
    &&& report matches Some(error) ==> (observed matches Err((_, original)) && error == original)
}

pub open spec fn guardian_bind_rule<T, D, E>(observed: Result<Option<T>, E>, directory: D, bound: Result<Option<(T, D)>, E>) -> bool {
    &&& (bound == Ok(None)) <==> observed == Ok(None)
    &&& bound matches Ok(Some((child, files))) ==> observed == Ok(Some(child)) && files == directory
    &&& bound matches Err(error) ==> observed == Err(error)
}

pub open spec fn guardian_launch_options_rule<P, T>(directory: P, token_file: T, options: GuardedLaunchOptions<P, T>) -> bool {
    &&& options.directory.0@ == "CMA_DESKTOP_GENERATION_DIR"@
    &&& options.directory.1 == directory
    &&& options.token_file.0@ == "CMA_DESKTOP_TOKEN_FILE"@
    &&& options.token_file.1 == token_file
    &&& options.retain_after_drop
}

pub open spec fn guardian_cleanup_result_rule<T, E>(observed: Result<Result<(), E>, T>, cleanup: Result<(), GuardianCleanupError<E>>) -> bool {
    &&& (cleanup is Ok) <==> (observed matches Ok(result) && result is Ok)
    &&& cleanup matches Err(GuardianCleanupError::Reap(error)) ==> observed == Ok(Err(error))
    &&& cleanup matches Err(GuardianCleanupError::Deadline(detail)) ==> observed is Err
        && detail@ == "desktop descendants exceeded the cleanup deadline"@
}

pub open spec fn guardian_command_rule<P>(executable: P, command: (P, &str)) -> bool {
    &&& command.0 == executable
    &&& command.1@ == "--desktop-generation-guardian"@
}

pub open spec fn guardian_control_error_rule<T, E>(observed: Result<T,E>, report: Option<E>) -> bool {
    &&& (report is None) <==> observed is Ok
    &&& report matches Some(error) ==> observed == Err(error)
}

}
