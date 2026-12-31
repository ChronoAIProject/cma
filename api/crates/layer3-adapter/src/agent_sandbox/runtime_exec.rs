//! Original Layer 3 runtime stream, relay commands and failure observations.
use super::*;
use cma_sandbox_adapter::{
    runtime_exec::{self, RelayOpenError, RelayReadFailure},
    runtime_exec_policy::RelayReadinessFailure,
};
use tokio::io::AsyncRead;
use tokio::time::Instant;

#[cfg(test)]
use cma_sandbox_adapter::runtime_exec::READY;
#[cfg(test)]
use tokio::io::AsyncReadExt;

#[cfg(test)]
pub(super) const RELAY: &str = crate::runtime_control_relay::SCRIPT;

// formal: core — Record the same settled read failure from the exact readiness observation. | cma_sandbox_adapter::runtime_exec::read_ready
async fn read_ready(
    stream: &mut (impl AsyncRead + Unpin),
) -> std::result::Result<(), RelayReadinessFailure> {
    runtime_exec::read_ready(stream, |failure| {
        let observed = match failure {
            RelayReadFailure::Transport(error) => {
                crate::owner_protocol::settlement::transport_failure(&error)
            }
            RelayReadFailure::EndOfStream => ReceiverSettlementFailure::Unavailable,
            RelayReadFailure::InvalidPrefix => ReceiverSettlementFailure::Invalid,
        };
        NativeHttpObservation::record_origin(observed);
    })
    .await
}

// formal: core — Preserve the original native and legacy commands and attach readiness marker. | cma_sandbox_adapter::runtime_exec::open
pub(super) async fn open(
    client: &AgentSandboxClient,
    expected: &PodBinding,
    permit: Option<RuntimePermit>,
    completion_guard: Option<Box<dyn Send + 'static>>,
    deadline: Instant,
) -> Result<RuntimeStream> {
    match runtime_exec::open(
        (permit, completion_guard),
        |legacy, (permit, completion_guard)| async move {
            // Pre-relay runtime images close stdout immediately. Only that
            // unreadable native result reaches the original Python relay.
            let command: &[&str] = if legacy {
                &crate::runtime_control_relay::command()
            } else {
                &crate::runtime_control_relay::native_command()
            };
            open_with_command(client, expected, command, permit, completion_guard).await
        },
    )
    .await
    {
        Ok(stream) => {
            super::super::relay_readiness_retry::marker_ready();
            Ok(stream)
        }
        Err(RelayOpenError::Readiness(RelayReadinessFailure::Unreadable)) => {
            super::super::relay_readiness_retry::marker_failed(deadline);
            Err(unavailable("Kubernetes runtime relay did not become ready"))
        }
        Err(RelayOpenError::Readiness(RelayReadinessFailure::Invalid)) => {
            super::super::relay_readiness_retry::marker_invalid();
            Err(rejected("Kubernetes runtime relay readiness is invalid"))
        }
        Err(RelayOpenError::Other(error)) => Err(error),
    }
}

// formal: blocked — Assemble the exact Layer 3 stream with its permit before reading the marker. | Kubernetes AttachedProcess and Layer 3 RuntimeStream | Hand the original permit and completion guard back when the relay is unreadable or invalid. Preserve Layer 3 teardown and its fixture. | relay_readiness_distinguishes_an_early_close_from_protocol_rejection
async fn open_with_command(
    client: &AgentSandboxClient,
    expected: &PodBinding,
    command: &[&str],
    permit: Option<RuntimePermit>,
    completion_guard: Option<Box<dyn Send + 'static>>,
) -> std::result::Result<
    RuntimeStream,
    (
        RelayOpenError<AdapterError>,
        (Option<RuntimePermit>, Option<Box<dyn Send + 'static>>),
    ),
> {
    let relay = match runtime_exec::attach(
        &client.pods,
        &expected.pod_name,
        command,
        stream_error,
        unavailable,
    )
    .await
    {
        Ok(relay) => relay,
        Err(error) => return Err((RelayOpenError::Other(error), (permit, completion_guard))),
    };
    let mut stream = RuntimeStream {
        stream: Some(Box::new(relay.io)),
        owner: Some(StreamOwner::Exec(relay.process)),
        terminal: Some(relay.terminal),
        closed: false,
        failed: false,
        _permit: permit,
        completion_guard,
        #[cfg(test)]
        teardown_slot: client.stream_teardown_barrier.clone(),
    };
    match read_ready(&mut stream).await {
        Ok(()) => Ok(stream),
        Err(failure) => {
            let guards = (stream._permit.take(), stream.completion_guard.take());
            Err((RelayOpenError::Readiness(failure), guards))
        }
    }
}

#[cfg(test)]
#[path = "runtime_exec_tests.rs"]
mod tests;
