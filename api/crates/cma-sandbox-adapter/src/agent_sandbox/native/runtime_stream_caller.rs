//! Original Layer 3 admission, authority and Kubernetes transport callbacks.
use std::future::Future;

use super::{
    api_error, observe_receiver_dependency, rejected, unavailable, AgentSandboxClient, PodBinding,
    RuntimePermit,
};
use crate::hosted_conversation_transport::NativeRuntimeTransport;
use crate::native_http_observation::NativeHttpObservation;
use cma_sandbox_contract::receiver_settlement::ReceiverSettlementFailure;
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::error::{AdapterError, Result};
use crate::{
    runtime_stream::{admit_stream, open_verified_stream, portforward_stream},
    runtime_stream_policy::{runtime_stream_upgrade_refusal, StreamUpgradeRefusal},
};

pub use crate::runtime_stream::RuntimeStream;
pub(crate) use crate::runtime_stream::RuntimeStreamAdmission as RuntimeStreamKind;

#[path = "runtime_exec_caller.rs"]
mod exec;
#[path = "runtime_stream_receiver_caller.rs"]
mod receiver;
#[cfg(any(test, feature = "test-support"))]
#[path = "runtime_stream_test_support.rs"]
mod test_support;
#[cfg(any(test, feature = "test-support"))]
pub(super) use test_support::TeardownBarrierSlot;
#[cfg(any(test, feature = "test-support"))]
pub use test_support::TeardownControl;

#[cfg(not(any(test, feature = "test-support")))]
pub(super) type TeardownBarrierSlot = ();

#[cfg(not(any(test, feature = "test-support")))]
impl AgentSandboxClient {
    // formal: no decision — Return the original production stream directly.
    fn with_stream_teardown_fixture(&self, stream: RuntimeStream) -> RuntimeStream {
        stream
    }
}

impl AgentSandboxClient {
    // formal: no decision — Forward the same stream arguments with the original ready authorization.
    pub(crate) async fn runtime_stream(
        &self,
        runtime: &RuntimeHandle,
        expected: &PodBinding,
        kind: RuntimeStreamKind,
        transport: NativeRuntimeTransport,
    ) -> Result<RuntimeStream> {
        self.runtime_stream_after(runtime, expected, kind, transport, async { Ok(()) })
            .await
    }

    /// Connection setup is authorized by an already-held operation permit. The
    /// cached socket owns no request permit after the operation finishes, while
    /// `completion_guard` stays held until the underlying Kubernetes exec or
    /// port-forward driver task finishes tearing down.
    // formal: core — Reuse the original authority check before opening with the existing request guard. | cma_sandbox_adapter::agent_sandbox::capacity::admission::proves_capacity_request
    pub(crate) async fn runtime_request_stream(
        &self,
        runtime: &RuntimeHandle,
        expected: &PodBinding,
        transport: NativeRuntimeTransport,
        permit: &RuntimePermit,
        completion_guard: Box<dyn Send + 'static>,
    ) -> Result<RuntimeStream> {
        if !permit.proves_request(&self.runtime_capacity) {
            return Err(rejected("runtime request permit has a different authority"));
        }
        self.open_runtime_stream(
            runtime,
            expected,
            transport,
            None,
            Some(completion_guard),
            async { Ok(()) },
        )
        .await
    }

    /// Prepare only the unauthenticated connection before the actual Open receipt.
    // formal: core — Admit the actual stream kind before opening the selected transport. | cma_sandbox_adapter::runtime_stream::admit_stream
    pub(crate) async fn runtime_stream_after(
        &self,
        runtime: &RuntimeHandle,
        expected: &PodBinding,
        kind: RuntimeStreamKind,
        transport: NativeRuntimeTransport,
        authorized: impl Future<Output = Result<()>> + Send,
    ) -> Result<RuntimeStream> {
        let permit = admit_stream(&self.runtime_capacity, kind)?;
        self.open_runtime_stream(runtime, expected, transport, Some(permit), None, authorized)
            .await
    }

    // formal: blocked — Dispatch the original transport only inside the verified open. | Layer 3 NativeRuntimeTransport and original provider callbacks | All three variants keep their original route or refusal. | native_exec_readiness_failure_and_cancellation_never_send_runtime_credentials
    async fn open_runtime_stream(
        &self,
        runtime: &RuntimeHandle,
        expected: &PodBinding,
        transport: NativeRuntimeTransport,
        permit: Option<RuntimePermit>,
        completion_guard: Option<Box<dyn Send + 'static>>,
        authorized: impl Future<Output = Result<()>> + Send,
    ) -> Result<RuntimeStream> {
        open_verified_stream(
            expected,
            || self.pod_binding(runtime),
            |deadline| async move {
                match transport {
                    NativeRuntimeTransport::KubernetesPortforward => {
                        let stream = portforward_stream(
                            &self.pods,
                            expected,
                            (permit, completion_guard),
                            stream_error,
                            unavailable,
                        )
                        .await?;
                        Ok(self.with_stream_teardown_fixture(stream))
                    }
                    NativeRuntimeTransport::KubernetesExec => {
                        exec::open(self, expected, permit, completion_guard, deadline).await
                    }
                    NativeRuntimeTransport::Direct => {
                        Err(rejected("direct transport cannot open a Kubernetes stream"))
                    }
                }
            },
            authorized,
            |detail| {
                NativeHttpObservation::record_origin(ReceiverSettlementFailure::AuthorityLost);
                rejected(detail)
            },
            stream_deadline,
        )
        .await
    }
}

// formal: blocked — Apply the checked classification to the actual upgrade status. | kube Error and original Layer 3 error constructors | Preserve the generic API fallback and the receiver dependency observation. | runtime_stream_upgrade_error_preserves_layer3_receipts
fn stream_error(error: kube::Error) -> AdapterError {
    match error {
        error @ kube::Error::UpgradeConnection(
            kube::client::UpgradeConnectionError::ProtocolSwitch(status),
        ) => {
            observe_receiver_dependency(&error);
            match runtime_stream_upgrade_refusal(status.as_u16()) {
                StreamUpgradeRefusal::Capacity => {
                    AdapterError::AtCapacity("Kubernetes runtime stream was throttled".into())
                }
                StreamUpgradeRefusal::Rejected => {
                    rejected(&format!("Kubernetes rejected runtime stream ({status})"))
                }
                StreamUpgradeRefusal::Unavailable => {
                    unavailable("Kubernetes runtime stream upgrade failed")
                }
            }
        }
        other => api_error(other),
    }
}

// formal: no decision — Record the existing deadline category and construct its original error.
fn stream_deadline() -> AdapterError {
    NativeHttpObservation::record_origin(ReceiverSettlementFailure::Deadline);
    unavailable("Kubernetes runtime stream opening timed out")
}

#[cfg(test)]
#[test]
fn runtime_stream_upgrade_error_preserves_layer3_receipts() {
    use kube::client::UpgradeConnectionError::ProtocolSwitch;
    for code in [400, 401, 403, 405, 422, 429, 404, 503] {
        let status = http::StatusCode::from_u16(code).unwrap();
        let error = stream_error(kube::Error::UpgradeConnection(ProtocolSwitch(status)));
        match code {
            429 => assert!(matches!(error, AdapterError::AtCapacity(text)
                if text == "Kubernetes runtime stream was throttled")),
            400 | 401 | 403 | 405 | 422 => assert!(matches!(error, AdapterError::Rejected(text)
                if text == format!("Kubernetes rejected runtime stream ({status})"))),
            _ => assert!(matches!(error, AdapterError::Unavailable(text)
                if text == "Kubernetes runtime stream upgrade failed")),
        }
    }
    let other = kube::Error::Api(
        serde_json::from_value(serde_json::json!({
            "status": "Failure", "message": "fixture", "reason": "Forbidden", "code": 403,
        }))
        .unwrap(),
    );
    assert!(matches!(stream_error(other), AdapterError::Rejected(text)
        if text == "Kubernetes rejected Sandbox operation (403)"));
}
