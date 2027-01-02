use crate::manager_ownership::OwnerSession;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;

use super::{OpenDiagnostics, OutputRetention};

pub(super) struct BridgeInput {
    pub frame: Vec<u8>,
    pub authority: Option<OwnerSession>,
    pub stop: Option<QueuedStop>,
}

pub(super) struct QueuedStop {
    pub output: Arc<OutputRetention>,
    pub discarded: Arc<AtomicBool>,
}

#[cfg(test)]
pub(super) fn spawn_writer(
    stdin: impl AsyncWrite + Unpin + Send + 'static,
    input: mpsc::Receiver<BridgeInput>,
) {
    drop(spawn_writer_with_diagnostics(stdin, input, None));
}

pub(super) fn spawn_writer_with_diagnostics(
    mut stdin: impl AsyncWrite + Unpin + Send + 'static,
    mut input: mpsc::Receiver<BridgeInput>,
    open_diagnostics: Option<Arc<OpenDiagnostics>>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        while let Some(input) = input.recv().await {
            let permit = match input.authority {
                Some(authority) => match authority.permit().await {
                    Ok(permit) => Some(permit),
                    // Queued old-epoch bytes are rejected at the actual writer.
                    Err(_) => {
                        if let Some(stop) = &input.stop {
                            stop.discarded.store(true, Ordering::Release);
                            tracing::info!("exact prompt stop dropped before bridge write");
                        }
                        continue;
                    }
                },
                None => None,
            };
            if let Some(stop) = &input.stop {
                if stop.output.recovery_evidence().await.is_none()
                    || permit
                        .as_ref()
                        .and_then(|permit| permit.deadline())
                        .is_some_and(|deadline| deadline <= tokio::time::Instant::now())
                {
                    stop.discarded.store(true, Ordering::Release);
                    tracing::info!("exact prompt stop dropped before bridge write");
                    continue;
                }
            }
            if let Some(diagnostics) = &open_diagnostics {
                diagnostics.input(&input.frame);
            }
            let write = async {
                stdin.write_all(&input.frame).await?;
                stdin.write_all(b"\n").await?;
                stdin.flush().await
            };
            let result = match permit.as_ref().and_then(|permit| permit.deadline()) {
                Some(deadline) => tokio::time::timeout_at(deadline, write)
                    .await
                    .unwrap_or_else(|_| {
                        Err(std::io::Error::other(
                            "transport ownership expired during input",
                        ))
                    }),
                None => write.await,
            };
            if input.stop.is_some() {
                tracing::info!(written = result.is_ok(), "exact prompt stop bridge write");
            }
            if result.is_err() {
                break;
            }
        }
    })
}
