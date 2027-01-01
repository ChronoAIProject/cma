//! Own a native runtime stream, its provider task and its completion guard.
use std::{
    future::Future,
    io,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};

use super::{
    capacity::{RuntimeCapacityAuthority, RuntimeCapacityFailure, RuntimePermit},
    model_pod_binding::PodBinding,
    runtime_exec::ExecRelay,
    runtime_stream_policy::{
        runtime_stream_admission, runtime_stream_eof, runtime_stream_refuses_io,
        runtime_stream_remaining, runtime_stream_terminal, RuntimeStreamKind, OPEN_BUDGET_NANOS,
    },
};
use k8s_openapi::api::core::v1::Pod;
use kube::{
    api::{AttachedProcess, Portforwarder},
    Api,
};
use std::sync::Arc;
#[cfg(feature = "test-support")]
use fixture_teardown::{TeardownFixture, TeardownWait};
#[cfg(not(feature = "test-support"))]
use teardown::TeardownFixture;
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    time::Instant,
};

const RUNTIME_PORT: u16 = 9090;
const OPEN_TIMEOUT: Duration = Duration::from_nanos(OPEN_BUDGET_NANOS);

pub(crate) trait RuntimeIo: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> RuntimeIo for T {}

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
    completion_guard: CompletionGuard,
    teardown_fixture: TeardownFixture,
}

type CompletionGuard = Option<Box<dyn Send + 'static>>;

enum StreamOwner {
    Portforward(Portforwarder),
    Exec(AttachedProcess),
}
impl StreamOwner {
    // formal: blocked — Abort the original driver through its Kubernetes API. | Kubernetes provider task | Dispatch on the actual task owner. | native_exec_readiness_failure_and_cancellation_never_send_runtime_credentials
    fn abort(&self) {
        match self {
            Self::Portforward(owner) => owner.abort(),
            Self::Exec(owner) => owner.abort(),
        }
    }

    // formal: blocked — Join the original driver and retain cleanup ownership across its await. | Kubernetes provider task | Keep the original result ignored. | ephemeral_open_holds_physical_slot_until_stream_teardown_completes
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

/// A lane that may open a new native runtime stream.
pub struct RuntimeStreamAdmission(RuntimeStreamKind);

impl RuntimeStreamAdmission {
    pub const CONVERSATION: Self = Self(RuntimeStreamKind::Conversation);
    pub const CONTINUITY_CONVERSATION: Self = Self(RuntimeStreamKind::ContinuityConversation);
    pub const DESKTOP: Self = Self(RuntimeStreamKind::Desktop);
}

/// Production opens cannot pass a request from the policy vocabulary as admission.
///
/// ```compile_fail,E0308
/// use cma_sandbox_adapter::{
///     capacity::RuntimeCapacityAuthority,
///     runtime_stream::admit_stream,
///     runtime_stream_policy::RuntimeStreamKind,
/// };
/// use std::sync::Arc;
///
/// fn open_request(authority: &Arc<RuntimeCapacityAuthority>) {
///     let _permit = admit_stream(authority, RuntimeStreamKind::Request);
/// }
/// ```
// formal: blocked — Resolve the original admission to the actual capacity authority. | RuntimeCapacityAuthority and Wire permit and workload types | Both ordinary stream paths use the stream budget and continuity retains its reserve. | runtime_stream::stream_admission_and_refusal_keep_original_classes
pub fn admit_stream(
    authority: &Arc<RuntimeCapacityAuthority>,
    admission: RuntimeStreamAdmission,
) -> Result<RuntimePermit, RuntimeCapacityFailure> {
    let (kind, class) = runtime_stream_admission(admission.0);
    authority.try_acquire(kind, class)
}

// formal: blocked — Verify both Pod reads around the original open and authorization. | Tokio timeout, typed PodBinding equality and original provider callbacks | Sample remaining I/O time before authorization. Keep refusal and drop ordering on both binding checks. | runtime_stream::open_checks_the_actual_pod_on_both_sides_of_authorization
pub async fn open_verified_stream<T, E, Read, Open>(
    expected: &PodBinding,
    read_binding: impl Fn() -> Read,
    open: impl FnOnce(Instant) -> Open,
    authorized: impl Future<Output = Result<(), E>>,
    authority_lost: impl Fn(&str) -> E,
    deadline: impl Fn() -> E,
) -> Result<T, E>
where
    Read: Future<Output = Result<PodBinding, E>>,
    Open: Future<Output = Result<T, E>>,
{
    let started = Instant::now();
    let stream = tokio::time::timeout(OPEN_TIMEOUT, async {
        if read_binding().await? != *expected {
            return Err(authority_lost(
                "Sandbox Pod changed before runtime stream opened",
            ));
        }
        open(started + OPEN_TIMEOUT).await
    })
    .await
    .map_err(|_| deadline())??;
    let remaining = Duration::from_nanos(runtime_stream_remaining(started.elapsed().as_nanos()));
    authorized.await?;
    tokio::time::timeout(remaining, async {
        if read_binding().await? != *expected {
            return Err(authority_lost(
                "Sandbox Pod changed while runtime stream opened",
            ));
        }
        Ok(stream)
    })
    .await
    .map_err(|_| deadline())?
}

/// The permit and physical connection accounting carried by an open attempt.
pub type StreamGuards = (Option<RuntimePermit>, CompletionGuard);

// formal: blocked — Open the original fixed-port forwarding task and its two channels. | Kubernetes Portforwarder | Abort and join on either missing channel without exposing Kubernetes error-channel contents. | native_exec_readiness_failure_and_cancellation_never_send_runtime_credentials
pub async fn portforward_stream<E>(
    pods: &Api<Pod>,
    expected: &PodBinding,
    guards: StreamGuards,
    stream_error: impl FnOnce(kube::Error) -> E,
    unavailable: impl FnOnce(&str) -> E,
) -> Result<RuntimeStream, E> {
    let mut forwarder = pods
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
    Ok(RuntimeStream::new(
        stream,
        StreamOwner::Portforward(forwarder),
        Box::pin(async move {
            let _ = error.await;
            false
        }),
        guards,
    ))
}

impl RuntimeStream {
    // formal: no decision — Store the original stream, owner and guards in their open state.
    fn new(
        stream: impl RuntimeIo + 'static,
        owner: StreamOwner,
        terminal: Pin<Box<dyn Future<Output = bool> + Send>>,
        guards: StreamGuards,
    ) -> Self {
        let (permit, completion_guard) = guards;
        Self {
            stream: Some(Box::new(stream)),
            owner: Some(owner),
            terminal: Some(terminal),
            closed: false,
            failed: false,
            _permit: permit,
            completion_guard,
            teardown_fixture: Default::default(),
        }
    }

    // formal: no decision — Keep the exact attached exec channels, status and guards.
    pub fn from_exec(
        relay: ExecRelay<impl AsyncRead + AsyncWrite + Unpin + Send + 'static>,
        guards: StreamGuards,
    ) -> Self {
        Self::new(
            relay.io,
            StreamOwner::Exec(relay.process),
            relay.terminal,
            guards,
        )
    }

    /// Close the pipe and transfer its guards after an unsuccessful readiness read.
    ///
    /// ```compile_fail,E0382
    /// use cma_sandbox_adapter::runtime_stream::RuntimeStream;
    ///
    /// fn detach_and_reuse(mut stream: RuntimeStream) {
    ///     let guards = stream.into_failed_readiness_guards();
    ///     drop(stream);
    ///     drop(guards);
    /// }
    /// ```
    // formal: no decision — Close the pipe and move the original guards to the failed-readiness caller.
    pub fn into_failed_readiness_guards(mut self) -> StreamGuards {
        drop(self.stream.take());
        (self._permit.take(), self.completion_guard.take())
    }
}

impl RuntimeStream {
    // formal: blocked — Poll the actual provider terminal status before I/O. | Tokio Poll and owned provider task | Preserve the terminal observation, the original read and write rule and the abort on refusal. | runtime_stream::stream_terminal_and_eof_keep_buffered_reads
    fn check(&mut self, cx: &mut Context<'_>, writing: bool) -> io::Result<()> {
        let terminal = self
            .terminal
            .as_mut()
            .and_then(|status| match status.as_mut().poll(cx) {
                Poll::Ready(success) => Some(success),
                Poll::Pending => None,
            });
        (self.closed, self.failed) = runtime_stream_terminal(self.closed, self.failed, terminal);
        if terminal.is_some() {
            self.terminal = None;
        }
        if runtime_stream_refuses_io(self.closed, self.failed, writing) {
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

    // formal: blocked — Return the retained I/O stream or its original closed error. | Tokio I/O ownership | Preserve the BrokenPipe error and original text. | native_exec_success_status_preserves_buffered_stdout_and_refuses_writes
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
    // formal: no decision — Pass the original pipe, driver and guard to teardown.
    fn drop(&mut self) {
        let owner = self.owner.take();
        let guard = self.completion_guard.take();
        std::mem::take(&mut self.teardown_fixture).finish(&mut self.stream, owner, guard);
    }
}

#[cfg(not(feature = "test-support"))]
mod teardown {
    use super::{finish_stream, CompletionGuard, RuntimeIo, StreamOwner};

    #[derive(Default)]
    pub(super) struct TeardownFixture;

    impl TeardownFixture {
        // formal: no decision — Forward the owned production teardown inputs.
        pub(super) fn finish(
            self,
            stream: &mut Option<Box<dyn RuntimeIo>>,
            owner: Option<StreamOwner>,
            guard: CompletionGuard,
        ) {
            finish_stream(stream, owner, guard);
        }
    }
}

#[cfg(feature = "test-support")]
mod fixture_teardown {
    use super::*;

    pub(super) type TeardownWait = Pin<Box<dyn Future<Output = ()> + Send>>;

    #[derive(Default)]
    pub(super) struct TeardownFixture {
        pub(super) wait: Option<Box<dyn FnOnce() -> Option<TeardownWait> + Send>>,
    }

    /// Preserve request-stream admission for the original transport fixture.
    pub const REQUEST_STREAM_ADMISSION: RuntimeStreamAdmission =
        RuntimeStreamAdmission(RuntimeStreamKind::Request);

    impl TeardownFixture {
        // formal: blocked — Preserve the original fixture's drop-time barrier and release order. | Tokio runtime and Kubernetes owner | Wait before closing the pipe, abort and join the driver before releasing the slot. | ephemeral_open_holds_physical_slot_until_stream_teardown_completes
        pub(super) fn finish(
            self,
            stream: &mut Option<Box<dyn RuntimeIo>>,
            owner: Option<StreamOwner>,
            guard: CompletionGuard,
        ) {
            let wait = self.wait.and_then(|wait| wait());
            let Some(wait) = wait else {
                finish_stream(stream, owner, guard);
                return;
            };
            let Some(owner) = owner else {
                return;
            };
            let stream = stream.take();
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    wait.await;
                    drop(stream);
                    owner.abort();
                    owner.join().await;
                    drop(guard);
                });
            } else {
                drop(stream);
                owner.abort();
                drop(guard);
            }
        }
    }
}

#[cfg(feature = "test-support")]
impl RuntimeStream {
    // formal: no decision — Retain an optional deferred wait for the original teardown fixture.
    pub fn with_teardown_wait<F>(
        mut self,
        wait: impl FnOnce() -> Option<F> + Send + 'static,
    ) -> Self
    where
        F: Future<Output = ()> + Send + 'static,
    {
        self.teardown_fixture.wait = Some(Box::new(move || {
            wait().map(|future| Box::pin(future) as TeardownWait)
        }));
        self
    }
}

#[cfg(feature = "test-support")]
pub use fixture_teardown::REQUEST_STREAM_ADMISSION;

// formal: blocked — Release the original pipe and task before its teardown guard. | Tokio runtime and Kubernetes owner | Hold the physical slot through join when a runtime is available. | ephemeral_open_holds_physical_slot_until_stream_teardown_completes
fn finish_stream(
    stream: &mut Option<Box<dyn RuntimeIo>>,
    owner: Option<StreamOwner>,
    guard: CompletionGuard,
) {
    let Some(owner) = owner else {
        return;
    };
    drop(stream.take());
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
impl AsyncRead for RuntimeStream {
    // formal: blocked — Read buffered bytes and apply EOF to the actual poll and fill counts. | Tokio AsyncRead | Abort only for a completed zero-progress read with buffer space. | runtime_stream::stream_terminal_and_eof_keep_buffered_reads
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.check(cx, false)?;
        let before = buf.filled().len();
        let result = Pin::new(self.io_mut()?).poll_read(cx, buf);
        if runtime_stream_eof(
            matches!(&result, Poll::Ready(Ok(()))),
            before,
            buf.filled().len(),
            buf.remaining(),
        ) {
            self.closed = true;
            if let Some(owner) = &self.owner {
                owner.abort();
            }
        }
        result
    }
}
impl AsyncWrite for RuntimeStream {
    // formal: core — Require the original write permission before forwarding the actual bytes. | agent_sandbox::runtime_stream_policy::runtime_stream_refuses_io
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.check(cx, true)?;
        Pin::new(self.io_mut()?).poll_write(cx, buf)
    }
    // formal: core — Preserve the original read-side flush permission after successful terminal status. | agent_sandbox::runtime_stream_policy::runtime_stream_refuses_io
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        // HTTP keeps polling flush while it drains response bytes. A successful
        // exec exit must allow that no-op; new writes still fail in poll_write.
        // A failed or missing exec status continues to reject both operations.
        self.check(cx, false)?;
        Pin::new(self.io_mut()?).poll_flush(cx)
    }
    // formal: no decision — Forward shutdown to the original pipe without polling terminal status.
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(self.io_mut()?).poll_shutdown(cx)
    }
}
