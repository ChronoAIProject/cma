use tokio::io::{AsyncReadExt as _, BufReader};

#[path = "bridge_cancel_observation.rs"]
mod cancel;
#[path = "bridge_native_state.rs"]
mod state;
pub(super) use state::NativeObservation;

pub(super) fn spawn_diagnostics(stderr: tokio::process::ChildStderr, terminal_observation: bool) {
    tokio::spawn(async move {
        let mut stderr = BufReader::new(stderr);
        let mut buffer = [0_u8; 8 * 1024];
        let mut observations = terminal_observation.then(cancel::Reader::default);
        while let Ok(read) = stderr.read(&mut buffer).await {
            if read == 0 {
                break;
            }
            if let Some(reader) = &mut observations {
                reader.observe(&buffer[..read]);
            }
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
