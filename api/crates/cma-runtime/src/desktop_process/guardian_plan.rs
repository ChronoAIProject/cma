//! Custody of the guarded desktop launcher and its retained process directory.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("guardian_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const GUARDIAN_COMMAND: &str = "--desktop-generation-guardian";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DESKTOP_GENERATION_DIR_ENV: &str = "CMA_DESKTOP_GENERATION_DIR";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DESKTOP_TOKEN_FILE_ENV: &str = "CMA_DESKTOP_TOKEN_FILE";

#[cfg_attr(verus_keep_ghost, verus_spec(offset => ensures guardian_stat_offset_rule(stat, offset)))]
pub fn guardian_stat_offset(stat: &[u8]) -> Option<usize> {
    let mut offset = stat.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            offset <= stat@.len(),
            forall|end: int| offset < end <= stat@.len() && end >= 2
                ==> !guardian_stat_delimiter(stat@, end),
        decreases offset,
    ))]
    while offset >= 2 {
        if stat[offset - 2] == b')' && stat[offset - 1] == b' ' {
            return Some(offset);
        }
        offset -= 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct GuardianStatFields<'a> {
    pub parent: &'a str,
    pub group: &'a str,
    pub session: &'a str,
    pub start_ticks: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures guardian_stat_fields_rule(fields, selected)))]
pub fn guardian_stat_fields<'a>(fields: [Option<&'a str>; 20]) -> Option<GuardianStatFields<'a>> {
    use crate::desktop_process_identity::desktop_process_state_live;
    let Some(state) = fields[0] else { return None };
    if !desktop_process_state_live(state) {
        return None;
    }
    match (fields[1], fields[2], fields[3], fields[19]) {
        (Some(parent), Some(group), Some(session), Some(start_ticks)) => Some(GuardianStatFields {
            parent,
            group,
            session,
            start_ticks,
        }),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum GuardianLauncher<T, E> {
    Custody(T),
    AnnounceUnavailable { error: E, events: [u8; 2] },
}

#[cfg_attr(verus_keep_ghost, verus_spec(launcher => ensures guardian_launcher_rule(observed, stopped, reaped, launcher)))]
pub fn guardian_launcher<T, E>(
    observed: Result<T, E>,
    stopped: u8,
    reaped: u8,
) -> GuardianLauncher<T, E> {
    match observed {
        Ok(child) => GuardianLauncher::Custody(child),
        Err(error) => GuardianLauncher::AnnounceUnavailable {
            error,
            events: [stopped, reaped],
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum GuardianWake<T, E> {
    ControlClosed,
    Launcher(Result<T, E>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum GuardianWait<T, E> {
    StopLauncher,
    LauncherExited(T),
    Refuse(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures guardian_wait_rule(wake, next)))]
pub fn guardian_wait<T, E>(wake: GuardianWake<T, E>) -> GuardianWait<T, E> {
    match wake {
        GuardianWake::ControlClosed => GuardianWait::StopLauncher,
        GuardianWake::Launcher(Ok(status)) => GuardianWait::LauncherExited(status),
        GuardianWake::Launcher(Err(error)) => GuardianWait::Refuse(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum GuardianRelease {
    ReapDescendants,
    KillAndWaitThenReap,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures guardian_release_rule(exited, plan)))]
pub fn guardian_release(exited: bool) -> GuardianRelease {
    if exited {
        GuardianRelease::ReapDescendants
    } else {
        GuardianRelease::KillAndWaitThenReap
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures guardian_terminal_rule(cleanup, notification, reaped, complete)))]
pub fn guardian_terminal<E>(
    cleanup: Result<(), E>,
    notification: Result<(), E>,
    reaped: u8,
) -> Result<u8, E> {
    match (cleanup, notification) {
        (Err(error), _) | (Ok(()), Err(error)) => Err(error),
        (Ok(()), Ok(())) => Ok(reaped),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum GuardianReportEffect {
    Write([u8; 1]),
    Flush,
}

#[cfg_attr(verus_keep_ghost, verus_spec(effects => ensures guardian_report_rule(event, effects)))]
pub fn guardian_report(event: u8) -> [GuardianReportEffect; 2] {
    [
        GuardianReportEffect::Write([event]),
        GuardianReportEffect::Flush,
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct GuardianDirectory<'a> {
    pub parent: &'static str,
    pub prefix: &'static str,
    pub suffix: &'a str,
    pub mode: u32,
}

#[cfg_attr(verus_keep_ghost, verus_spec(directory => ensures guardian_directory_rule(suffix, directory)))]
pub fn guardian_directory(suffix: &str) -> GuardianDirectory<'_> {
    GuardianDirectory {
        parent: "/tmp",
        prefix: "cma-desktop-",
        suffix,
        mode: 0o700,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum GuardianRemove {
    File(&'static str),
    Directory,
}

#[cfg_attr(verus_keep_ghost, verus_spec(targets => ensures guardian_remove_rule(targets)))]
pub fn guardian_remove() -> [GuardianRemove; 5] {
    [
        GuardianRemove::File("token-ready"),
        GuardianRemove::File("display.sock"),
        GuardianRemove::File("rfb.sock"),
        GuardianRemove::File("omarchy-ready"),
        GuardianRemove::Directory,
    ]
}

#[cfg_attr(verus_keep_ghost, verus_spec(report => ensures guardian_remove_error_rule(observed, missing, report)))]
pub fn guardian_remove_error<E>(observed: Result<(), (u32, E)>, missing: u32) -> Option<E> {
    match observed {
        Err((kind, error)) if kind != missing => Some(error),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(bound => ensures guardian_bind_rule(observed, directory, bound)))]
pub fn guardian_bind<T, D, E>(
    observed: Result<Option<T>, E>,
    directory: D,
) -> Result<Option<(T, D)>, E> {
    match observed {
        Ok(Some(process)) => Ok(Some((process, directory))),
        Ok(None) => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct GuardedLaunchOptions<P, T> {
    pub directory: (&'static str, P),
    pub token_file: (&'static str, T),
    pub retain_after_drop: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(options => ensures guardian_launch_options_rule(directory, token_file, options)))]
pub fn guardian_launch_options<P, T>(directory: P, token_file: T) -> GuardedLaunchOptions<P, T> {
    GuardedLaunchOptions {
        directory: (DESKTOP_GENERATION_DIR_ENV, directory),
        token_file: (DESKTOP_TOKEN_FILE_ENV, token_file),
        retain_after_drop: true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(cleanup => ensures guardian_cleanup_result_rule(observed, cleanup)))]
pub fn guardian_cleanup_result<T, E>(
    observed: Result<Result<(), E>, T>,
) -> Result<(), GuardianCleanupError<E>> {
    match observed {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => Err(GuardianCleanupError::Reap(error)),
        Err(_) => Err(GuardianCleanupError::Deadline(
            "desktop descendants exceeded the cleanup deadline",
        )),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum GuardianCleanupError<E> {
    Reap(E),
    Deadline(&'static str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(command => ensures guardian_command_rule(executable, command)))]
pub fn guardian_command<P>(executable: P) -> (P, &'static str) {
    (executable, GUARDIAN_COMMAND)
}

#[cfg_attr(verus_keep_ghost, verus_spec(report => ensures guardian_control_error_rule(observed, report)))]
pub fn guardian_control_error<T, E>(observed: Result<T, E>) -> Option<E> {
    match observed {
        Ok(_) => None,
        Err(error) => Some(error),
    }
}
