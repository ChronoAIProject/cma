//! Fixed stdio relay inside the owned runtime container; credentials use stdin only.
use super::*;
use kube::api::AttachParams;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::time::Instant;

pub(super) const READY: &[u8] = b"CMA-EXEC-1\n";
#[cfg(test)]
pub(super) const RELAY: &str = crate::runtime_control_relay::SCRIPT;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RelayReadinessFailure {
    Unreadable,
    Invalid,
}

async fn read_ready(
    stream: &mut (impl AsyncRead + Unpin),
) -> std::result::Result<(), RelayReadinessFailure> {
    let mut bytes = [0; READY.len()];
    let mut received = 0;
    while received < bytes.len() {
        let count = stream.read(&mut bytes[received..]).await.map_err(|error| {
            NativeHttpObservation::record_origin(
                crate::owner_protocol::settlement::transport_failure(&error),
            );
            RelayReadinessFailure::Unreadable
        })?;
        if count == 0 {
            NativeHttpObservation::record_origin(ReceiverSettlementFailure::Unavailable);
            return Err(RelayReadinessFailure::Unreadable);
        }
        received += count;
        if bytes[..received] != READY[..received] {
            NativeHttpObservation::record_origin(ReceiverSettlementFailure::Invalid);
            return Err(RelayReadinessFailure::Invalid);
        }
    }
    Ok(())
}

pub(super) async fn open(
    client: &AgentSandboxClient,
    expected: &PodBinding,
    permit: Option<RuntimePermit>,
    completion_guard: Option<Box<dyn Send + 'static>>,
    deadline: Instant,
) -> Result<RuntimeStream> {
    let mut parameters = AttachParams::default()
        .container("runtime")
        .stdin(true)
        .stdout(true)
        .stderr(false)
        .tty(false);
    parameters.max_stdin_buf_size = Some(64 * 1024);
    parameters.max_stdout_buf_size = Some(64 * 1024);
    let mut process = client
        .pods
        .exec(
            &expected.pod_name,
            crate::runtime_control_relay::native_command(),
            &parameters,
        )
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
    // AttachedProcess aborts on drop, including cancellation before readiness/fencing.
    let mut stream = RuntimeStream {
        stream: Some(Box::new(tokio::io::join(stdout, stdin))),
        owner: Some(StreamOwner::Exec(process)),
        terminal: Some(Box::pin(async move {
            status.await.as_ref().and_then(|s| s.status.as_deref()) == Some("Success")
        })),
        closed: false,
        failed: false,
        _permit: permit,
        completion_guard,
        #[cfg(test)]
        teardown_slot: client.stream_teardown_barrier.clone(),
    };
    match read_ready(&mut stream).await {
        Ok(()) => super::super::relay_readiness_retry::marker_ready(),
        Err(RelayReadinessFailure::Unreadable) => {
            super::super::relay_readiness_retry::marker_failed(deadline);
            return Err(unavailable("Kubernetes runtime relay did not become ready"));
        }
        Err(RelayReadinessFailure::Invalid) => {
            super::super::relay_readiness_retry::marker_invalid();
            return Err(rejected("Kubernetes runtime relay readiness is invalid"));
        }
    }
    Ok(stream)
}

#[cfg(test)]
#[path = "runtime_exec_tests.rs"]
mod tests;
