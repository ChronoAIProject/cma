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
    match open_with_command(
        client,
        expected,
        &crate::runtime_control_relay::native_command(),
        permit,
        completion_guard,
    )
    .await
    {
        Ok(stream) => {
            super::super::relay_readiness_retry::marker_ready();
            Ok(stream)
        }
        Err((RelayOpenError::Unreadable, permit, completion_guard)) => {
            // Rolling-upgrade compatibility: pre-`--relay` runtime-contract-4
            // images exit immediately with 0 bytes on stdout. Fall back to the
            // legacy Python relay before surfacing unavailability.
            match open_with_command(
                client,
                expected,
                &crate::runtime_control_relay::command(),
                permit,
                completion_guard,
            )
            .await
            {
                Ok(stream) => {
                    super::super::relay_readiness_retry::marker_ready();
                    Ok(stream)
                }
                Err((RelayOpenError::Unreadable, _, _)) => {
                    super::super::relay_readiness_retry::marker_failed(deadline);
                    Err(unavailable("Kubernetes runtime relay did not become ready"))
                }
                Err((RelayOpenError::Invalid, _, _)) => {
                    super::super::relay_readiness_retry::marker_invalid();
                    Err(rejected("Kubernetes runtime relay readiness is invalid"))
                }
                Err((RelayOpenError::Other(err), _, _)) => Err(err),
            }
        }
        Err((RelayOpenError::Invalid, _, _)) => {
            super::super::relay_readiness_retry::marker_invalid();
            Err(rejected("Kubernetes runtime relay readiness is invalid"))
        }
        Err((RelayOpenError::Other(err), _, _)) => Err(err),
    }
}

enum RelayOpenError {
    Unreadable,
    Invalid,
    Other(AdapterError),
}

async fn open_with_command(
    client: &AgentSandboxClient,
    expected: &PodBinding,
    command: &[&str],
    permit: Option<RuntimePermit>,
    completion_guard: Option<Box<dyn Send + 'static>>,
) -> std::result::Result<
    RuntimeStream,
    (
        RelayOpenError,
        Option<RuntimePermit>,
        Option<Box<dyn Send + 'static>>,
    ),
> {
    let mut parameters = AttachParams::default()
        .container("runtime")
        .stdin(true)
        .stdout(true)
        .stderr(false)
        .tty(false);
    parameters.max_stdin_buf_size = Some(64 * 1024);
    parameters.max_stdout_buf_size = Some(64 * 1024);
    let mut process = match client
        .pods
        .exec(&expected.pod_name, command.iter().copied(), &parameters)
        .await
    {
        Ok(process) => process,
        Err(error) => {
            return Err((
                RelayOpenError::Other(stream_error(error)),
                permit,
                completion_guard,
            ))
        }
    };
    let Some(stdin) = process.stdin() else {
        process.abort();
        let _ = process.join().await;
        return Err((
            RelayOpenError::Other(unavailable("Kubernetes runtime stdin is absent")),
            permit,
            completion_guard,
        ));
    };
    let Some(stdout) = process.stdout() else {
        process.abort();
        let _ = process.join().await;
        return Err((
            RelayOpenError::Other(unavailable("Kubernetes runtime stdout is absent")),
            permit,
            completion_guard,
        ));
    };
    let Some(status) = process.take_status() else {
        process.abort();
        let _ = process.join().await;
        return Err((
            RelayOpenError::Other(unavailable("Kubernetes runtime status is absent")),
            permit,
            completion_guard,
        ));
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
        Ok(()) => Ok(stream),
        Err(RelayReadinessFailure::Unreadable) => {
            let permit = stream._permit.take();
            let completion_guard = stream.completion_guard.take();
            Err((RelayOpenError::Unreadable, permit, completion_guard))
        }
        Err(RelayReadinessFailure::Invalid) => {
            let permit = stream._permit.take();
            let completion_guard = stream.completion_guard.take();
            Err((RelayOpenError::Invalid, permit, completion_guard))
        }
    }
}

#[cfg(test)]
#[path = "runtime_exec_tests.rs"]
mod tests;
