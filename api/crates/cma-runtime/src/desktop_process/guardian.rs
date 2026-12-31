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

use cma_runtime::desktop_process_identity::{
    desktop_leader_identity, desktop_peer_identity, desktop_process_state_live,
};
use tokio::process::Command;

use super::{DesktopLaunch, GENERATION_DIR_ENV, TOKEN_FILE_ENV};
use crate::config::RuntimeConfig;

pub(crate) const COMMAND: &str = "--desktop-generation-guardian";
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

fn live_process_stat(pid: i32) -> Option<(i32, i32, i32, u64)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, fields) = stat.rsplit_once(") ")?;
    let mut fields = fields.split_whitespace();
    if !desktop_process_state_live(fields.next()?) {
        return None;
    }
    let parent = fields.next()?.parse().ok()?;
    let group = fields.next()?.parse().ok()?;
    let session = fields.next()?.parse().ok()?;
    // The iterator starts at field 7. Kernel starttime is field 22.
    let ticks = fields.nth(15)?.parse().ok()?;
    Some((parent, group, session, ticks))
}

pub(crate) async fn run() -> Result<(), String> {
    supervise(Command::new(super::LAUNCHER), report).await
}

async fn supervise(
    mut launcher: Command,
    notify: impl Fn(u8) -> Result<(), String>,
) -> Result<(), String> {
    // Also enforce custody at the entry point so a direct invocation cannot
    // leave its descendants with the runtime's adopted-child reaper.
    if unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) } == -1 {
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
            if let Err(error) = io::stdin().read(&mut [0]) {
                tracing::warn!(%error, "desktop guardian control closed");
            }
            let _ = closed.send(());
        })
        .map_err(|error| format!("start desktop guardian control: {error}"))?;
    let mut launcher = match launcher.spawn() {
        Ok(launcher) => launcher,
        Err(error) => {
            tracing::warn!(%error, "desktop launcher could not start");
            notify(STOPPED)?;
            return notify(REAPED);
        }
    };
    let exited = tokio::select! {
        biased;
        _ = closing => false,
        status = launcher.wait() => {
            let status = status.map_err(|error| format!("wait for desktop launcher: {error}"))?;
            tracing::warn!(%status, "desktop launcher exited");
            true
        }
    };
    let stopped = notify(STOPPED);
    tokio::time::timeout(CLEANUP_LIMIT, async {
        if !exited {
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
    .await
    .map_err(|_| "desktop descendants exceeded the cleanup deadline".to_string())??;
    stopped?;
    notify(REAPED)
}

#[cfg(test)]
mod tests;

fn report(event: u8) -> Result<(), String> {
    let mut output = io::stdout().lock();
    output
        .write_all(&[event])
        .and_then(|()| output.flush())
        .map_err(|error| format!("write desktop guardian status: {error}"))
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
    pub(super) fn create() -> std::io::Result<Self> {
        use std::os::unix::fs::DirBuilderExt as _;

        let path = std::path::Path::new("/tmp")
            .join(format!("cma-desktop-{}", uuid::Uuid::new_v4().simple()));
        let token_map = std::sync::Arc::new(super::transport::token_map::create()?);
        std::fs::DirBuilder::new().mode(0o700).create(&path)?;
        Ok(Self { path, token_map })
    }
}

impl Drop for GenerationDirectory {
    fn drop(&mut self) {
        for result in [
            std::fs::remove_file(self.path.join("token-ready")),
            std::fs::remove_file(self.path.join("display.sock")),
            std::fs::remove_file(self.path.join("rfb.sock")),
            std::fs::remove_file(self.path.join("omarchy-ready")),
            std::fs::remove_dir(&self.path),
        ] {
            match result {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    tracing::warn!(%error, "could not remove desktop generation files");
                }
                _ => {}
            }
        }
    }
}

impl super::DesktopProcess {
    pub(super) fn start_guarded(
        config: &RuntimeConfig,
        launch: &DesktopLaunch,
    ) -> std::io::Result<Option<Self>> {
        let files = GenerationDirectory::create()?;
        let mut command = Command::new(std::env::current_exe()?);
        command
            .arg(COMMAND)
            .env_clear()
            .envs(&config.install_env)
            .env(GENERATION_DIR_ENV, &files.path)
            .env(
                TOKEN_FILE_ENV,
                super::transport::token_map::endpoint(&files.token_map),
            )
            .current_dir(&config.home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        Ok(
            Self::spawn_with_gate(command, false, launch)?.map(|mut process| {
                process.guard_files = Some(files);
                process
            }),
        )
    }
}
