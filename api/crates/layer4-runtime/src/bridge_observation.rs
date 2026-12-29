use super::{
    stale_turn, BridgeInput, OpenDiagnostics, Outbound, OutputRetention, Pending, MAX_FRAME_BYTES,
};
use cma_runtime_wire::agent::AgentLaunch;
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
use tokio::sync::Mutex;

#[path = "bridge_startup.rs"]
mod startup;
#[path = "bridge_native_state.rs"]
mod state;
pub(super) use startup::Startup;
pub(super) use state::NativeObservation;

pub(super) fn spawn_process(
    launch: &AgentLaunch,
    spawn_dir: &std::path::Path,
    environment: &BTreeMap<String, String>,
    cgroup_procs: Option<&File>,
) -> io::Result<tokio::process::Child> {
    // On Linux the slot custodian leads the session and starts the program.
    #[cfg(target_os = "linux")]
    let mut process = crate::slot_custodian::command()?;
    #[cfg(not(target_os = "linux"))]
    let mut process = tokio::process::Command::new(&launch.program);
    #[cfg(not(target_os = "linux"))]
    process.args(&launch.args);
    process
        .current_dir(spawn_dir)
        .env_clear()
        .envs(environment)
        .env("HOME", &launch.home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(target_os = "linux")]
    crate::slot_custodian::delegate(&mut process, &launch.program, &launch.args);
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
            #[cfg(all(test, target_os = "linux"))]
            crate::slot_custodian::fixture_stdio()?;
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
    reaped: tokio::sync::watch::Sender<Option<Result<std::process::ExitStatus, String>>>,
) {
    tokio::spawn(async move {
        let result = match child.wait().await {
            Ok(status) => {
                tracing::info!(%status, "agent bridge exited");
                Ok(status)
            }
            Err(error) => {
                tracing::warn!(%error, "agent bridge wait failed");
                Err(format!("agent bridge wait failed: {error}"))
            }
        };
        drop(managed);
        reaped.send_replace(Some(result));
    });
}

pub(super) struct OutputObserver {
    pub(super) native: Option<Arc<Mutex<NativeObservation>>>,
    pub(super) stale_turn: Option<Arc<Mutex<Option<stale_turn::Stop>>>>,
    pub(super) diagnostics: Arc<OpenDiagnostics>,
    pub(super) startup: Arc<Startup>,
    pub(super) input: tokio::sync::mpsc::Sender<BridgeInput>,
}

pub(super) fn spawn_reader(
    stdout: tokio::process::ChildStdout,
    output: tokio::sync::broadcast::Sender<Outbound>,
    pending: Arc<Mutex<Pending>>,
    retained_output: Arc<OutputRetention>,
    observer: OutputObserver,
) -> tokio::task::AbortHandle {
    let reader = tokio::spawn(async move {
        let mut stdout = BufReader::new(stdout);
        let mut chunk = [0_u8; 8 * 1024];
        let mut frame = Vec::new();
        let mut discarding = false;
        loop {
            let read = match stdout.read(&mut chunk).await {
                Ok(0) => break,
                Ok(read) => read,
                Err(error) => {
                    tracing::warn!(%error, "agent bridge output failed");
                    retained_output.gap().await;
                    break;
                }
            };
            for byte in &chunk[..read] {
                if *byte == b'\n' {
                    if discarding {
                        retained_output.gap().await;
                        pending.lock().await.gap();
                    } else {
                        publish(
                            std::mem::take(&mut frame),
                            &output,
                            &pending,
                            &retained_output,
                            &observer,
                        )
                        .await;
                    }
                    frame.clear();
                    discarding = false;
                } else if !discarding {
                    if frame.len() == MAX_FRAME_BYTES {
                        frame.clear();
                        discarding = true;
                    } else {
                        frame.push(*byte);
                    }
                }
            }
        }
        if discarding {
            retained_output.gap().await;
            pending.lock().await.gap();
        } else if !frame.is_empty() {
            if observer.stale_turn.is_some() {
                // A partially delivered fence cannot establish the end of output.
                retained_output.gap().await;
            } else {
                publish(frame, &output, &pending, &retained_output, &observer).await;
            }
        }
        retained_output.finish().await;
    });
    reader.abort_handle()
}

async fn publish(
    frame: Vec<u8>,
    output: &tokio::sync::broadcast::Sender<Outbound>,
    pending: &Arc<Mutex<Pending>>,
    retained_output: &OutputRetention,
    observer: &OutputObserver,
) {
    observer.diagnostics.output(&frame);
    if let Some(reply) = observer.startup.observe_sign_in(&frame) {
        let _ = observer
            .input
            .send(BridgeInput {
                frame: reply,
                authority: None,
                stop: None,
            })
            .await;
        return;
    }
    if let Some((reply, result)) = observer.startup.take_reply(&frame) {
        if let Some(observation) = &observer.native {
            observation.lock().await.output(&frame);
        }
        let _ = reply.send(result);
        return;
    }
    publish_native(
        frame,
        output,
        pending,
        retained_output,
        &observer.native,
        observer.stale_turn.as_deref(),
    )
    .await;
}

pub(super) async fn publish_native(
    frame: Vec<u8>,
    output: &tokio::sync::broadcast::Sender<Outbound>,
    pending: &Arc<Mutex<Pending>>,
    retained_output: &OutputRetention,
    observation: &Option<Arc<Mutex<NativeObservation>>>,
    stale_turn: Option<&Mutex<Option<stale_turn::Stop>>>,
) {
    if let (Some(stale_turn), Some(observation)) = (stale_turn, observation) {
        if stale_turn::observe_fence(stale_turn, retained_output, observation, &frame).await {
            return;
        }
    }
    if let Some(observation) = observation {
        // A full output window can await an ACK. Mark the in-flight boundary
        // instead of holding a state lock across backpressure.
        observation.lock().await.pending_output = true;
        retained_output.retain(&frame).await;
        let mut observed = observation.lock().await;
        observed.output(&frame);
        observed.pending_output = false;
    } else {
        retained_output.retain(&frame).await;
    }
    if output.send(Outbound::Frame(frame.clone())).is_err() {
        pending.lock().await.push(frame);
    }
}
