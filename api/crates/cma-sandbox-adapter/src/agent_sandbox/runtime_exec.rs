//! Read the fixed native runtime exec relay without consuming its payload.

use std::{future::Future, io, pin::Pin};

use k8s_openapi::api::core::v1::Pod;
use kube::{
    api::{AttachParams, AttachedProcess},
    Api,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};

use super::runtime_exec_policy::{
    relay_accepts_prefix, relay_success_status, relay_uses_legacy, RelayReadinessFailure,
};

pub const READY: &[u8] = b"CMA-EXEC-1\n";

pub enum RelayReadFailure {
    Transport(io::Error),
    EndOfStream,
    InvalidPrefix,
}

pub enum RelayOpenError<E> {
    Readiness(RelayReadinessFailure),
    Other(E),
}

pub struct ExecRelay<T> {
    pub process: AttachedProcess,
    pub io: T,
    pub terminal: Pin<Box<dyn Future<Output = bool> + Send>>,
}

// formal: blocked — Read only the readiness marker and classify its live prefix. | Tokio AsyncRead and original observation callback | Advance by the returned byte count, keep a nonempty matching prefix until completion, and stop on bad prefix, zero or read error. | native_exec::relay_keeps_payload_after_the_exact_marker
pub async fn read_ready(
    stream: &mut (impl AsyncRead + Unpin),
    observe: impl FnOnce(RelayReadFailure),
) -> Result<(), RelayReadinessFailure> {
    let mut bytes = [0; READY.len()];
    let mut received = 0;
    while received < bytes.len() {
        let count = match stream.read(&mut bytes[received..]).await {
            Ok(count) => count,
            Err(error) => {
                observe(RelayReadFailure::Transport(error));
                return Err(RelayReadinessFailure::Unreadable);
            }
        };
        if count == 0 {
            observe(RelayReadFailure::EndOfStream);
            return Err(RelayReadinessFailure::Unreadable);
        }
        received += count;
        if !relay_accepts_prefix(&bytes[..received], READY) {
            observe(RelayReadFailure::InvalidPrefix);
            return Err(RelayReadinessFailure::Invalid);
        }
    }
    Ok(())
}

// formal: blocked — Open the same named Pod, command and three attached channels. | Kubernetes AttachedProcess and Tokio IO | Keep the fixed container and buffers. On missing stdin, stdout or status, abort and join before returning the original failure. | native_exec::relay_keeps_payload_after_the_exact_marker
pub async fn attach<E>(
    pods: &Api<Pod>,
    name: &str,
    command: &[&str],
    stream_error: impl FnOnce(kube::Error) -> E,
    unavailable: impl FnOnce(&str) -> E,
) -> Result<ExecRelay<impl AsyncRead + AsyncWrite + Unpin + Send>, E> {
    let mut parameters = AttachParams::default()
        .container("runtime")
        .stdin(true)
        .stdout(true)
        .stderr(false)
        .tty(false);
    parameters.max_stdin_buf_size = Some(64 * 1024);
    parameters.max_stdout_buf_size = Some(64 * 1024);
    let mut process = pods
        .exec(name, command.iter().copied(), &parameters)
        .await
        .map_err(stream_error)?;
    let Some(stdin) = process.stdin() else {
        process.abort();
        let _ = process.join().await;
        return Err(unavailable("Kubernetes runtime stdin is absent"));
    };
    let Some(stdout) = process.stdout() else {
        process.abort();
        let _ = process.join().await;
        return Err(unavailable("Kubernetes runtime stdout is absent"));
    };
    let Some(status) = process.take_status() else {
        process.abort();
        let _ = process.join().await;
        return Err(unavailable("Kubernetes runtime status is absent"));
    };
    Ok(ExecRelay {
        process,
        io: tokio::io::join(stdout, stdin),
        terminal: Box::pin(async move {
            relay_success_status(status.await.as_ref().and_then(|s| s.status.as_deref()))
        }),
    })
}

// formal: blocked — Retry once on the original unreadable native relay outcome and carry its exact guards. | Original async provider open callback, guard ownership and typed error | Invalid readiness and transport refusal return directly. The legacy attempt returns its own result without a third call. | native_exec::relay_falls_back_only_on_unreadable_native
pub async fn open<T, G, E, F>(
    guard: G,
    mut open_attempt: impl FnMut(bool, G) -> F,
) -> Result<T, RelayOpenError<E>>
where
    F: Future<Output = Result<T, (RelayOpenError<E>, G)>>,
{
    match open_attempt(false, guard).await {
        Ok(stream) => Ok(stream),
        Err((RelayOpenError::Readiness(failure), guard)) if relay_uses_legacy(failure) => {
            open_attempt(true, guard).await.map_err(|(error, _)| error)
        }
        Err((error, _)) => Err(error),
    }
}
