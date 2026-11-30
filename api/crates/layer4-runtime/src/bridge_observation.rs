use super::OpenDiagnostics;
use layer3_adapter::AgentLaunch;
use std::collections::BTreeMap;
use std::fs::File;
use std::io;
#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd as _;
#[cfg(unix)]
use std::os::unix::process::CommandExt as _;
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::{AsyncReadExt as _, BufReader};

#[path = "bridge_native_state.rs"]
mod state;
pub(super) use state::NativeObservation;

pub(super) fn spawn_process(
    launch: &AgentLaunch,
    environment: &BTreeMap<String, String>,
    cgroup_procs: Option<&File>,
) -> io::Result<tokio::process::Child> {
    let mut process = tokio::process::Command::new(&launch.program);
    process
        .args(&launch.args)
        .current_dir(&launch.cwd)
        .env_clear()
        .envs(environment)
        .env("HOME", &launch.home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(not(target_os = "linux"))]
    if cgroup_procs.is_some() {
        return Err(io::Error::from(io::ErrorKind::Unsupported));
    }
    #[cfg(target_os = "linux")]
    let cgroup_procs = cgroup_procs.map(File::try_clone).transpose()?;
    #[cfg(unix)]
    // Only async-signal-safe syscalls run between fork and exec. The child
    // writes 0 to move itself, so the kernel completes membership before
    // any executable code can run.
    unsafe {
        process.as_std_mut().pre_exec(move || {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            #[cfg(target_os = "linux")]
            if let Some(file) = &cgroup_procs {
                let pid = b"0\n";
                let written = libc::write(file.as_raw_fd(), pid.as_ptr().cast(), pid.len());
                if written == -1 {
                    return Err(io::Error::last_os_error());
                }
                if written != pid.len() as isize {
                    return Err(io::Error::from_raw_os_error(libc::EIO));
                }
            }
            Ok(())
        });
    }
    process.spawn()
}

pub(super) fn spawn_diagnostics(
    stderr: tokio::process::ChildStderr,
    open_diagnostics: Arc<OpenDiagnostics>,
) {
    tokio::spawn(async move {
        let mut stderr = BufReader::new(stderr);
        let mut buffer = [0_u8; 8 * 1024];
        while let Ok(read) = stderr.read(&mut buffer).await {
            if read == 0 {
                break;
            }
            open_diagnostics.stderr(&buffer[..read]);
            tracing::debug!(bytes = read, "agent bridge wrote diagnostics");
        }
    });
}

pub(super) fn spawn_reaper(
    mut child: tokio::process::Child,
    managed: crate::writer_fence::ManagedChild,
    ended: tokio::sync::watch::Sender<bool>,
) {
    tokio::spawn(async move {
        match child.wait().await {
            Ok(status) => tracing::info!(%status, "agent bridge exited"),
            Err(error) => tracing::warn!(%error, "agent bridge wait failed"),
        }
        drop(managed);
        ended.send_replace(true);
    });
}
