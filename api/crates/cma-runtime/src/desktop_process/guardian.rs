//! Each supervised desktop has its own Linux subreaper.
//!
//! Helpers that start another session still return to this process when
//! orphaned. The runtime can retain its managed group leader until the
//! guardian proves it has reaped every descendant.

use cma_runtime::desktop_lifecycle::{
    desktop_descendant_target, desktop_reap_step, desktop_signal_error, DesktopReapStep,
};
use std::io::{self, Read as _, Write as _};
use std::process::Stdio;
use std::time::Duration;

use cma_runtime::desktop_guardian_plan::{
    guardian_bind, guardian_cleanup_result, guardian_command, guardian_control_error,
    guardian_directory, guardian_launch_options, guardian_launcher, guardian_release,
    guardian_remove, guardian_remove_error, guardian_report, guardian_stat_fields,
    guardian_stat_offset, guardian_terminal, guardian_wait, GuardianCleanupError, GuardianLauncher,
    GuardianRelease, GuardianRemove, GuardianReportEffect, GuardianWait, GuardianWake,
    GUARDIAN_COMMAND,
};
use cma_runtime::desktop_process_identity::{desktop_leader_identity, desktop_peer_identity};
use cma_runtime::desktop_process_state::desktop_pre_exec;
use tokio::process::Command;

use super::DesktopLaunch;
use crate::config::RuntimeConfig;

pub(crate) const COMMAND: &str = GUARDIAN_COMMAND;
pub(super) const STOPPED: u8 = 1;
pub(super) const REAPED: u8 = 2;
pub(super) const CLEANUP_LIMIT: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(20);

// formal: core — Read the process record and apply the checked leader identity. | desktop_process_identity::desktop_leader_identity
pub(super) fn leader_start_ticks(pid: i32) -> Option<u64> {
    let record = live_process_stat(pid)?;
    desktop_leader_identity(pid, std::process::id().cast_signed(), record)
}

// formal: core — Read the process record and apply the checked peer session. | desktop_process_identity::desktop_peer_identity
pub(super) fn peer_start_ticks(pid: i32, leader: i32) -> Option<u64> {
    let (_, _, session, ticks) = live_process_stat(pid)?;
    desktop_peer_identity(leader, session, ticks)
}

// formal: core — Select the exact process stat delimiter and live identity fields before parsing numbers. | desktop_guardian_plan::guardian_stat_fields
fn live_process_stat(pid: i32) -> Option<(i32, i32, i32, u64)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let offset = guardian_stat_offset(stat.as_bytes())?;
    let mut fields = stat[offset..].split_whitespace();
    // proc_pid_stat(5) places state at field 3 and starttime at field 22.
    let observed = guardian_stat_fields(std::array::from_fn(|_| fields.next()))?;
    Some((
        observed.parent.parse().ok()?,
        observed.group.parse().ok()?,
        observed.session.parse().ok()?,
        observed.start_ticks.parse().ok()?,
    ))
}

// formal: no decision — Run the guardian with the configured desktop launcher and status writer.
pub(crate) async fn run() -> Result<(), String> {
    supervise(Command::new(super::LAUNCHER), report).await
}

// formal: core — Apply the checked launcher observation, ordered cleanup and terminal event. | desktop_guardian_plan::guardian_terminal
async fn supervise(
    mut launcher: Command,
    notify: impl Fn(u8) -> Result<(), String>,
) -> Result<(), String> {
    // Also enforce custody at the entry point so a direct invocation cannot
    // leave its descendants with the runtime's adopted-child reaper.
    // PR_SET_CHILD_SUBREAPER(2) returns -1 on native failure.
    if !desktop_pre_exec(unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) }) {
        return Err(format!(
            "configure desktop subreaper: {}",
            io::Error::last_os_error()
        ));
    }
    launcher
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .kill_on_drop(true);
    let (closed, closing) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("desktop-guardian-control".into())
        .spawn(move || {
            // The runtime owns the write end. A byte or EOF both stop this
            // generation, including when the runtime itself has exited.
            if let Some(error) = guardian_control_error(io::stdin().read(&mut [0])) {
                tracing::warn!(%error, "desktop guardian control closed");
            }
            let _ = closed.send(());
        })
        .map_err(|error| format!("start desktop guardian control: {error}"))?;
    let mut launcher = match guardian_launcher(launcher.spawn(), STOPPED, REAPED) {
        GuardianLauncher::Custody(launcher) => launcher,
        GuardianLauncher::AnnounceUnavailable { error, events } => {
            tracing::warn!(%error, "desktop launcher could not start");
            for event in events {
                notify(event)?;
            }
            return Ok(());
        }
    };
    let wake = tokio::select! {
        biased;
        _ = closing => GuardianWake::ControlClosed,
        status = launcher.wait() => GuardianWake::Launcher(status),
    };
    let exited = match guardian_wait(wake) {
        GuardianWait::StopLauncher => false,
        GuardianWait::LauncherExited(status) => {
            tracing::warn!(%status, "desktop launcher exited");
            true
        }
        GuardianWait::Refuse(error) => return Err(format!("wait for desktop launcher: {error}")),
    };
    let stopped = notify(STOPPED);
    let observed = tokio::time::timeout(CLEANUP_LIMIT, async {
        if matches!(
            guardian_release(exited),
            GuardianRelease::KillAndWaitThenReap
        ) {
            launcher
                .start_kill()
                .map_err(|error| format!("stop desktop launcher: {error}"))?;
            launcher
                .wait()
                .await
                .map_err(|error| format!("reap desktop launcher: {error}"))?;
        }
        reap_descendants().await
    })
    .await;
    let cleanup = guardian_cleanup_result(observed).map_err(|error| match error {
        GuardianCleanupError::Reap(error) => error,
        GuardianCleanupError::Deadline(detail) => detail.to_owned(),
    });
    notify(guardian_terminal(cleanup, stopped, REAPED)?)
}

#[cfg(test)]
mod tests;

// formal: core — Write and flush the exact selected guardian event. | desktop_guardian_plan::guardian_report
fn report(event: u8) -> Result<(), String> {
    let mut output = io::stdout().lock();
    for effect in guardian_report(event) {
        match effect {
            GuardianReportEffect::Write(bytes) => output.write_all(&bytes),
            GuardianReportEffect::Flush => output.flush(),
        }
        .map_err(|error| format!("write desktop guardian status: {error}"))?;
    }
    Ok(())
}

// formal: core — Apply the checked descendant selection, signal error and wait observations. | desktop_lifecycle::desktop_reap_step
async fn reap_descendants() -> Result<(), String> {
    let guardian = cma_runtime::desktop_process_identity::desktop_managed_pid(std::process::id())
        .ok_or("invalid guardian PID")?;
    loop {
        for (pid, record) in crate::writer_process::process_table()? {
            if let Some(pid) = desktop_descendant_target(guardian, pid, record.parent, record.state)
            {
                // This process alone reaps its adopted children. A child
                // discovered here still owns its PID while we signal it.
                let status = unsafe { libc::kill(pid, libc::SIGKILL) };
                let error = io::Error::last_os_error();
                if desktop_signal_error(status, error.raw_os_error(), libc::ESRCH) {
                    return Err(format!("stop desktop descendant: {error}"));
                }
            }
        }
        loop {
            let status = unsafe { libc::waitpid(-1, std::ptr::null_mut(), libc::WNOHANG) };
            let error = io::Error::last_os_error();
            // waitpid(2) uses ECHILD after reaping and EINTR when interrupted.
            match desktop_reap_step(status, error.raw_os_error(), libc::ECHILD, libc::EINTR) {
                DesktopReapStep::Retry => continue,
                DesktopReapStep::ObserveAgain => break,
                DesktopReapStep::Complete => return Ok(()),
                DesktopReapStep::Refuse => return Err(format!("reap desktop descendant: {error}")),
            }
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

pub(super) struct GenerationDirectory {
    pub(super) path: std::path::PathBuf,
    pub(super) token_map: std::sync::Arc<std::fs::File>,
}

impl GenerationDirectory {
    // formal: core — Create the exact named guardian directory with its selected mode. | desktop_guardian_plan::guardian_directory
    pub(super) fn create() -> std::io::Result<Self> {
        use std::os::unix::fs::DirBuilderExt as _;

        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let plan = guardian_directory(&suffix);
        let path =
            std::path::Path::new(plan.parent).join(format!("{}{}", plan.prefix, plan.suffix));
        let token_map = std::sync::Arc::new(super::transport::token_map::create()?);
        std::fs::DirBuilder::new().mode(plan.mode).create(&path)?;
        Ok(Self { path, token_map })
    }
}

impl Drop for GenerationDirectory {
    // formal: core — Remove the original names in order and report only meaningful native errors. | desktop_guardian_plan::guardian_remove
    fn drop(&mut self) {
        let removed = guardian_remove().map(|target| match target {
            GuardianRemove::File(name) => std::fs::remove_file(self.path.join(name)),
            GuardianRemove::Directory => std::fs::remove_dir(&self.path),
        });
        for result in removed {
            let observed = result.map_err(|error| (error.kind() as u32, error));
            if let Some(error) =
                guardian_remove_error(observed, std::io::ErrorKind::NotFound as u32)
            {
                tracing::warn!(%error, "could not remove desktop generation files");
            }
        }
    }
}

impl super::DesktopProcess {
    // formal: core — Apply the checked guardian arguments and attach custody only to the spawned child. | desktop_guardian_plan::guardian_bind
    pub(super) fn start_guarded(
        config: &RuntimeConfig,
        launch: &DesktopLaunch,
    ) -> std::io::Result<Option<Self>> {
        let files = GenerationDirectory::create()?;
        let (executable, flag) = guardian_command(std::env::current_exe()?);
        let options = guardian_launch_options(
            &files.path,
            super::transport::token_map::endpoint(&files.token_map),
        );
        let mut command = Command::new(executable);
        command
            .arg(flag)
            .env_clear()
            .envs(&config.install_env)
            .env(options.directory.0, options.directory.1)
            .env(options.token_file.0, &options.token_file.1)
            .current_dir(&config.home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let observed = Self::spawn_with_gate(command, !options.retain_after_drop, launch);
        Ok(guardian_bind(observed, files)?.map(|(mut process, files)| {
            process.guard_files = Some(files);
            process
        }))
    }
}
