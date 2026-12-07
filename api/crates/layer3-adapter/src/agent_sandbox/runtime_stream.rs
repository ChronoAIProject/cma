//! Authenticated Kubernetes streams to the fixed runtime port; no local listener.
use std::{
    future::Future,
    io,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};

use super::{
    api_error, observe_receiver_dependency, rejected, unavailable, AgentSandboxClient, PodBinding,
    RuntimePermit, RuntimePermitKind, RuntimeWorkloadClass,
};
use crate::hosted::{NativeHttpObservation, NativeRuntimeTransport};
use crate::owner_protocol::ReceiverSettlementFailure;
use crate::{AdapterError, Result, RuntimeHandle};
use kube::api::{AttachedProcess, Portforwarder};
use kube::ResourceExt;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

#[path = "runtime_exec.rs"]
mod exec;
#[cfg(test)]
#[path = "runtime_stream_test_support.rs"]
mod test_support;
#[cfg(test)]
pub(super) use test_support::TeardownBarrierSlot;

const RUNTIME_PORT: u16 = 9090;
const OPEN_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) trait RuntimeIo: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> RuntimeIo for T {}

pub(crate) enum RuntimeStreamKind {
    #[cfg(test)]
    Request,
    Conversation,
    ContinuityConversation,
    Desktop,
}

/// Owns the forwarding task for precisely as long as its stream is usable.
/// Kubernetes error-channel contents are deliberately excluded from errors/logs.
pub struct RuntimeStream {
    stream: Option<Box<dyn RuntimeIo>>,
    owner: Option<StreamOwner>,
    // true denotes a successful exec exit; its buffered stdout must still drain.
    terminal: Option<Pin<Box<dyn Future<Output = bool> + Send>>>,
    closed: bool,
    failed: bool,
    _permit: Option<RuntimePermit>,
    completion_guard: Option<Box<dyn Send + 'static>>,
    #[cfg(test)]
    teardown_slot: TeardownBarrierSlot,
}

enum StreamOwner {
    Portforward(Portforwarder),
    Exec(AttachedProcess),
}
impl StreamOwner {
    fn abort(&self) {
        match self {
            Self::Portforward(owner) => owner.abort(),
            Self::Exec(owner) => owner.abort(),
        }
    }

    async fn join(self) {
        match self {
            Self::Portforward(owner) => {
                let _ = owner.join().await;
            }
            Self::Exec(owner) => {
                let _ = owner.join().await;
            }
        }
    }
}

impl AgentSandboxClient {
    pub(crate) async fn observe_replacement_receiver(
        &self,
        runtime: &RuntimeHandle,
        predecessor: &PodBinding,
        sandbox_id: &str,
        generation: u64,
    ) -> Result<PodBinding> {
        let unresolved = || unavailable("Replacement predecessor receiver absence is unconfirmed");
        let (name, uid) = super::parse_handle(runtime)?;
        if name != predecessor.sandbox_name
            || uid != predecessor.sandbox_uid
            || predecessor.pod_uid.is_empty()
            || predecessor
                .runtime_generation
                .is_none_or(|source| source == 0 || source >= generation)
        {
            return Err(rejected(
                "Replacement predecessor differs from the captured receiver",
            ));
        }
        let member = self.get(runtime).await?.ok_or_else(unresolved)?;
        if member.name_any() != name
            || member.metadata.deletion_timestamp.is_some()
            || !super::model::ready(&member)
            || member.annotations().get("cma/sandbox").map(String::as_str) != Some(sandbox_id)
            || member.annotations().get("cma/runtime-generation") != Some(&generation.to_string())
            || member
                .data
                .pointer("/spec/operatingMode")
                .and_then(|mode| mode.as_str())
                != Some("Running")
        {
            return Err(unresolved());
        }
        let pod = self
            .pools
            .member_successor_pod(name, uid, &predecessor.pod_uid)
            .await?;
        if !super::model::owned_pod(&pod, &self.config, name, uid) {
            return Err(unresolved());
        }
        let binding = super::model::runtime_pod_binding(&member, &pod)?;
        let after = self.get(runtime).await?.ok_or_else(unresolved)?;
        if after != member {
            return Err(unresolved());
        }
        Ok(binding)
    }

    pub(crate) async fn verify_paused_receiver_absent(
        &self,
        runtime: &RuntimeHandle,
        expected: &PodBinding,
        sandbox_id: &str,
        generation: u64,
    ) -> Result<()> {
        let (name, uid) = super::parse_handle(runtime)?;
        if name != expected.sandbox_name
            || uid != expected.sandbox_uid
            || expected.pod_uid.is_empty()
            || generation == 0
            || expected.runtime_generation != Some(generation)
        {
            return Err(rejected("Pause binding differs from the captured receiver"));
        }
        let absent = || unavailable("Suspended Sandbox receiver absence is unconfirmed");
        let before = self.get(runtime).await?.ok_or_else(absent)?;
        let generation = generation.to_string();
        if before.name_any() != name
            || before.metadata.deletion_timestamp.is_some()
            || before
                .data
                .pointer("/spec/operatingMode")
                .and_then(|mode| mode.as_str())
                != Some("Suspended")
            || before.annotations().get("cma/sandbox").map(String::as_str) != Some(sandbox_id)
            || before.annotations().get("cma/runtime-generation") != Some(&generation)
        {
            return Err(absent());
        }
        if self
            .pools
            .pod_absence_version(name, uid, Some(&expected.pod_uid))
            .await?
            .is_none()
            || (expected.pod_name != name
                && self
                    .pools
                    .pod_absence_version(&expected.pod_name, uid, Some(&expected.pod_uid))
                    .await?
                    .is_none())
        {
            return Err(absent());
        }
        let after = self.get(runtime).await?.ok_or_else(absent)?;
        if before.resource_version() != after.resource_version() || before != after {
            return Err(absent());
        }
        Ok(())
    }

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
    pub(crate) async fn runtime_stream_after(
        &self,
        runtime: &RuntimeHandle,
        expected: &PodBinding,
        kind: RuntimeStreamKind,
        transport: NativeRuntimeTransport,
        authorized: impl Future<Output = Result<()>> + Send,
    ) -> Result<RuntimeStream> {
        let (kind, class) = match kind {
            #[cfg(test)]
            RuntimeStreamKind::Request => {
                (RuntimePermitKind::Request, RuntimeWorkloadClass::Ordinary)
            }
            RuntimeStreamKind::Conversation | RuntimeStreamKind::Desktop => {
                (RuntimePermitKind::Stream, RuntimeWorkloadClass::Ordinary)
            }
            RuntimeStreamKind::ContinuityConversation => {
                (RuntimePermitKind::Stream, RuntimeWorkloadClass::Continuity)
            }
        };
        let permit = self.runtime_capacity.try_acquire(kind, class)?;
        self.open_runtime_stream(runtime, expected, transport, Some(permit), None, authorized)
            .await
    }

    async fn open_runtime_stream(
        &self,
        runtime: &RuntimeHandle,
        expected: &PodBinding,
        transport: NativeRuntimeTransport,
        permit: Option<RuntimePermit>,
        completion_guard: Option<Box<dyn Send + 'static>>,
        authorized: impl Future<Output = Result<()>> + Send,
    ) -> Result<RuntimeStream> {
        let started = tokio::time::Instant::now();
        let stream = tokio::time::timeout(OPEN_TIMEOUT, async {
            if self.pod_binding(runtime).await? != *expected {
                NativeHttpObservation::record_origin(ReceiverSettlementFailure::AuthorityLost);
                return Err(rejected("Sandbox Pod changed before runtime stream opened"));
            }
            let stream = match transport {
                NativeRuntimeTransport::KubernetesPortforward => {
                    self.portforward_stream(expected, permit, completion_guard)
                        .await?
                }
                NativeRuntimeTransport::KubernetesExec => {
                    exec::open(
                        self,
                        expected,
                        permit,
                        completion_guard,
                        started + OPEN_TIMEOUT,
                    )
                    .await?
                }
                NativeRuntimeTransport::Direct => {
                    return Err(rejected("direct transport cannot open a Kubernetes stream"));
                }
            };
            Ok(stream)
        })
        .await
        .map_err(|_| stream_deadline())??;
        // Waiting for the control mutation does not consume the stream I/O
        // deadline; a slow Open retains its existing independent timeout.
        let remaining = OPEN_TIMEOUT.saturating_sub(started.elapsed());
        authorized.await?;
        tokio::time::timeout(remaining, async {
            if self.pod_binding(runtime).await? != *expected {
                NativeHttpObservation::record_origin(ReceiverSettlementFailure::AuthorityLost);
                return Err(rejected("Sandbox Pod changed while runtime stream opened"));
            }
            // No runtime request or token has been sent before both identity checks pass.
            Ok(stream)
        })
        .await
        .map_err(|_| stream_deadline())?
    }

    async fn portforward_stream(
        &self,
        expected: &PodBinding,
        permit: Option<RuntimePermit>,
        completion_guard: Option<Box<dyn Send + 'static>>,
    ) -> Result<RuntimeStream> {
        let mut forwarder = self
            .pods
            .portforward(&expected.pod_name, &[RUNTIME_PORT])
            .await
            .map_err(stream_error)?;
        let Some(stream) = forwarder.take_stream(RUNTIME_PORT) else {
            forwarder.abort();
            let _ = forwarder.join().await;
            return Err(unavailable("Kubernetes runtime stream is absent"));
        };
        let Some(error) = forwarder.take_error(RUNTIME_PORT) else {
            forwarder.abort();
            let _ = forwarder.join().await;
            return Err(unavailable("Kubernetes runtime error channel is absent"));
        };
        // Construct the drop guard before the next await, including timeout cancellation.
        Ok(RuntimeStream {
            stream: Some(Box::new(stream)),
            owner: Some(StreamOwner::Portforward(forwarder)),
            terminal: Some(Box::pin(async move {
                let _ = error.await;
                false
            })),
            closed: false,
            failed: false,
            _permit: permit,
            completion_guard,
            #[cfg(test)]
            teardown_slot: self.stream_teardown_barrier.clone(),
        })
    }
}

fn stream_error(error: kube::Error) -> AdapterError {
    match error {
        error @ kube::Error::UpgradeConnection(
            kube::client::UpgradeConnectionError::ProtocolSwitch(status),
        ) => {
            observe_receiver_dependency(&error);
            match status.as_u16() {
                429 => AdapterError::AtCapacity("Kubernetes runtime stream was throttled".into()),
                400 | 401 | 403 | 405 | 422 => {
                    rejected(&format!("Kubernetes rejected runtime stream ({status})"))
                }
                _ => unavailable("Kubernetes runtime stream upgrade failed"),
            }
        }
        other => api_error(other),
    }
}

fn stream_deadline() -> AdapterError {
    NativeHttpObservation::record_origin(ReceiverSettlementFailure::Deadline);
    unavailable("Kubernetes runtime stream opening timed out")
}

impl RuntimeStream {
    fn check(&mut self, cx: &mut Context<'_>, writing: bool) -> io::Result<()> {
        if let Some(terminal) = &mut self.terminal {
            if let Poll::Ready(success) = terminal.as_mut().poll(cx) {
                self.closed = true;
                self.failed = !success;
                self.terminal = None;
            }
        }
        if self.failed || (writing && self.closed) {
            if let Some(owner) = &self.owner {
                owner.abort();
            }
            Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "Kubernetes runtime stream closed",
            ))
        } else {
            Ok(())
        }
    }

    fn io_mut(&mut self) -> io::Result<&mut Box<dyn RuntimeIo>> {
        self.stream.as_mut().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::BrokenPipe,
                "Kubernetes runtime stream closed",
            )
        })
    }
}
impl Drop for RuntimeStream {
    fn drop(&mut self) {
        let owner = self.owner.take();
        let guard = self.completion_guard.take();
        #[cfg(test)]
        let barrier = self
            .teardown_slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let Some(owner) = owner else {
            return;
        };
        #[cfg(test)]
        if let Some(barrier) = barrier {
            let stream = self.stream.take();
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    barrier.hold().await;
                    drop(stream);
                    owner.abort();
                    owner.join().await;
                    drop(guard);
                });
                return;
            }
            drop(stream);
            owner.abort();
            drop(guard);
            return;
        }
        drop(self.stream.take());
        owner.abort();
        if let Some(guard) = guard {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    owner.join().await;
                    drop(guard);
                });
            }
        }
    }
}
impl AsyncRead for RuntimeStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.check(cx, false)?;
        let before = buf.filled().len();
        let result = Pin::new(self.io_mut()?).poll_read(cx, buf);
        if matches!(&result, Poll::Ready(Ok(())))
            && buf.filled().len() == before
            && buf.remaining() > 0
        {
            self.closed = true;
            if let Some(owner) = &self.owner {
                owner.abort();
            }
        }
        result
    }
}
impl AsyncWrite for RuntimeStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.check(cx, true)?;
        Pin::new(self.io_mut()?).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        // HTTP keeps polling flush while it drains response bytes. A successful
        // exec exit must allow that no-op; new writes still fail in poll_write.
        // A failed or missing exec status continues to reject both operations.
        self.check(cx, false)?;
        Pin::new(self.io_mut()?).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(self.io_mut()?).poll_shutdown(cx)
    }
}
