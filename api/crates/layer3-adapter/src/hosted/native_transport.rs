//! HTTP over an authenticated Kubernetes stream; never retry a sent operation.
use crate::agent_sandbox::RuntimeWorkloadScope;
use hyper_util::rt::TokioIo;

use super::*;
use crate::agent_sandbox::{RuntimeStream, RuntimeStreamKind};
use crate::owner_protocol::ReceiverSettlementFailure as SettlementFailure;

use super::native_pool::{AbortOnDrop, NativeConnection, NativeLease};

#[path = "native_transport/caller_witness.rs"]
pub(super) mod caller_witness;
#[path = "native_transport/ephemeral.rs"]
pub(super) mod ephemeral;

// Observations stay with the waiting caller even when a body read is cancelled.
// Other native HTTP users retain the same request and error contract.
#[derive(Default)]
pub(crate) struct NativeHttpObservation {
    status: std::sync::atomic::AtomicU16,
    oversized: std::sync::atomic::AtomicBool,
    connection_failure: std::sync::atomic::AtomicBool,
    request_started: std::sync::atomic::AtomicBool,
    settlement_origin: std::sync::Mutex<Option<SettlementFailure>>,
}

tokio::task_local! {
    static HTTP_OBSERVATION: Arc<NativeHttpObservation>;
}

impl NativeHttpObservation {
    pub(super) fn status(&self) -> Option<u16> {
        let status = self.status.load(std::sync::atomic::Ordering::Acquire);
        (status != 0).then_some(status)
    }

    pub(super) fn record_status(&self, status: u16) {
        self.status
            .store(status, std::sync::atomic::Ordering::Release);
    }

    pub(super) fn clear(&self) {
        self.status.store(0, std::sync::atomic::Ordering::Release);
        *self.settlement_origin.lock().unwrap() = None;
        self.oversized
            .store(false, std::sync::atomic::Ordering::Release);
        self.connection_failure
            .store(false, std::sync::atomic::Ordering::Release);
        self.request_started
            .store(false, std::sync::atomic::Ordering::Release);
    }

    pub(super) fn record_request_started(&self) {
        self.request_started
            .store(true, std::sync::atomic::Ordering::Release);
    }

    pub(super) fn request_started(&self) -> bool {
        self.request_started
            .load(std::sync::atomic::Ordering::Acquire)
    }

    pub(super) fn record_connection_failure(&self) {
        self.connection_failure
            .store(true, std::sync::atomic::Ordering::Release);
    }

    pub(super) fn connection_failed(&self) -> bool {
        self.connection_failure
            .load(std::sync::atomic::Ordering::Acquire)
    }

    pub(super) fn oversized(&self) -> bool {
        self.oversized.load(std::sync::atomic::Ordering::Acquire)
    }

    pub(super) async fn observe<F: std::future::Future>(
        self: &Arc<Self>,
        operation: F,
    ) -> F::Output {
        HTTP_OBSERVATION.scope(self.clone(), operation).await
    }

    pub(super) fn settlement_origin(&self) -> Option<SettlementFailure> {
        *self.settlement_origin.lock().unwrap()
    }

    pub(crate) fn record_origin(origin: SettlementFailure) {
        let _ = HTTP_OBSERVATION.try_with(|observation| {
            *observation.settlement_origin.lock().unwrap() = Some(origin);
        });
    }

    fn record_http_failure(error: &hyper::Error) {
        if crate::receiver_failure::connection_error(error) || error.is_timeout() {
            let _ =
                HTTP_OBSERVATION.try_with(|observation| observation.record_connection_failure());
        }
        Self::record_origin(crate::owner_protocol::settlement::hyper_failure(error));
    }

    fn record_oversized() {
        let _ = HTTP_OBSERVATION.try_with(|observation| {
            observation
                .oversized
                .store(true, std::sync::atomic::Ordering::Release);
        });
    }
}

pub(super) struct NativeHttpResponse {
    pub status: http::StatusCode,
    pub bytes: Vec<u8>,
    pub content_type: Option<http::HeaderValue>,
    pub desktop_state: Option<&'static str>,
    lease: NativeLease,
}

impl NativeHttpResponse {
    pub async fn recycle(self) -> crate::Result<Vec<u8>> {
        self.lease.recycle().await?;
        Ok(self.bytes)
    }
}

// A warm stream can outlive Pod ownership while any admission step waits.
async fn track_wait<F: std::future::Future>(future: F, queued: &mut bool) -> F::Output {
    tokio::pin!(future);
    std::future::poll_fn(|cx| {
        let result = future.as_mut().poll(cx);
        *queued |= result.is_pending();
        result
    })
    .await
}

impl ProviderHostedControlTransport {
    pub(super) async fn native_stream(
        &self,
        endpoint: &RuntimeEndpoint,
        kind: RuntimeStreamKind,
    ) -> crate::Result<RuntimeStream> {
        let (RuntimeDiscovery::AgentSandbox(client), Some((handle, binding))) =
            (&self.client, endpoint.native_binding())
        else {
            return Err(AdapterError::Rejected(
                "runtime stream has no native authority".into(),
            ));
        };
        client
            .runtime_stream(handle, binding, kind, self.native_transport)
            .await
    }

    async fn native_request_stream(
        &self,
        endpoint: &RuntimeEndpoint,
        permit: &crate::agent_sandbox::RuntimePermit,
        completion_guard: impl Send + 'static,
    ) -> crate::Result<RuntimeStream> {
        let (RuntimeDiscovery::AgentSandbox(client), Some((handle, binding))) =
            (&self.client, endpoint.native_binding())
        else {
            return Err(AdapterError::Rejected(
                "runtime request has no native authority".into(),
            ));
        };
        client
            .runtime_request_stream(
                handle,
                binding,
                self.native_transport,
                permit,
                Box::new(completion_guard),
            )
            .await
    }

    pub(super) async fn native_http(
        &self,
        endpoint: &RuntimeEndpoint,
        method: http::Method,
        url: url::Url,
        body: Vec<u8>,
        limit: usize,
    ) -> crate::Result<NativeHttpResponse> {
        self.native_http_for(
            endpoint,
            method,
            url,
            body,
            limit,
            (
                native_pool::NativeHttpLane::Control,
                RuntimeWorkloadClass::Ordinary,
            ),
        )
        .await
    }

    pub(super) async fn native_http_for(
        &self,
        endpoint: &RuntimeEndpoint,
        method: http::Method,
        url: url::Url,
        body: Vec<u8>,
        limit: usize,
        policy: (native_pool::NativeHttpLane, RuntimeWorkloadClass),
    ) -> crate::Result<NativeHttpResponse> {
        let Some((runtime, pod)) = endpoint.native_binding() else {
            return Err(native_pool::retired());
        };
        let digest = endpoint
            .native_identity()
            .and_then(|identity| identity.request_sha256.as_deref());
        let (lease, _request) =
            crate::agent_sandbox::relay_readiness_retry::prepare(runtime, pod, digest, |fresh| {
                let _ = HTTP_OBSERVATION.try_with(|observation| observation.clear());
                Box::pin(self.prepare_native_http(endpoint, policy, fresh))
            })
            .await?;
        let mut cancelled = lease.slot.cancellation();
        let cancellation = async {
            // Release the watch read guard before select drops the lease.
            // Dropping the last slot owner writes to this same watch channel.
            let _ = cancelled.wait_for(|cancelled| *cancelled).await;
        };
        tokio::select! { biased;
            _ = cancellation => Err(cancelled_exchange()),
            result = self.native_http_once(endpoint, method, url, body, limit, lease) => result,
        }
    }

    pub(super) async fn prepare_native_http(
        &self,
        endpoint: &RuntimeEndpoint,
        policy: (native_pool::NativeHttpLane, RuntimeWorkloadClass),
        fresh: bool,
    ) -> crate::Result<(NativeLease, crate::agent_sandbox::RuntimePermit)> {
        let (lane, class) = policy;
        let class = class.effective();
        let mut queued = false;
        let (_wake, slot) = {
            let slot = track_wait(
                self.native_slot_for_class(endpoint, lane, class),
                &mut queued,
            )
            .await
            .inspect_err(|error| {
                if matches!(error, AdapterError::RuntimeCapacity(_)) {
                    NativeHttpObservation::record_origin(SettlementFailure::Unavailable);
                }
            })?;
            (native_pool::session::NotifyOnDrop(slot.wake_handle()), slot)
        };
        let mut cancelled = slot.cancellation();
        let exchange = async {
            let mut lease =
                track_wait(self.native_checkout(endpoint, slot.clone()), &mut queued).await?;
            // Acquire the shared request permit only after exclusive checkout so
            // queued slot waiters hold zero permits and cannot starve Ownership.
            let request =
                match track_wait(self.runtime_capacity.acquire_request(class), &mut queued).await {
                    Ok(request) => request,
                    Err(error) => {
                        NativeHttpObservation::record_origin(SettlementFailure::Unavailable);
                        if lease.connection.is_some() {
                            let _ = lease.recycle().await;
                        }
                        return Err(error.into());
                    }
                };
            if fresh
                || match lease.connection.as_mut() {
                    Some(connection) => connection.sender.ready().await.is_err(),
                    None => false,
                }
            {
                lease.connection.take();
            }
            if lease.connection.is_some() {
                // A pinned stream can stay live while its Pod changes controller.
                // Stop and purge must prove the named binding even without a wait.
                if lane == native_pool::NativeHttpLane::Ownership
                    || endpoint.requires_slot_binding()
                    || (queued && endpoint.expects_mutation_response())
                {
                    let (RuntimeDiscovery::AgentSandbox(client), Some((handle, binding))) =
                        (&self.client, endpoint.native_binding())
                    else {
                        return Err(native_pool::retired());
                    };
                    let current = match client.pod_binding(handle).await {
                        Ok(current) => current,
                        Err(error) => {
                            if matches!(&error, AdapterError::Rejected(_)) {
                                self.discard_native_incarnation(endpoint, &slot).await;
                            } else {
                                self.discard_native_slot(endpoint, &slot).await;
                            }
                            return Err(error);
                        }
                    };
                    if current != *binding {
                        NativeHttpObservation::record_origin(SettlementFailure::AuthorityLost);
                        self.discard_native_incarnation(endpoint, &slot).await;
                        return Err(AdapterError::Rejected(
                            "Sandbox Pod changed before HTTP reuse".into(),
                        ));
                    }
                }
            } else {
                // Ensure any previous connection driver on this slot has exited
                // and dropped its RuntimeStream before opening a replacement.
                let driver_permit = slot
                    .driver_slot
                    .clone()
                    .acquire_owned()
                    .await
                    .map_err(|_| native_pool::retired())?;
                // Opening a new stream retains the original pre/post-open fences.
                if fresh {
                    let RuntimeDiscovery::AgentSandbox(client) = &self.client else {
                        return Err(native_pool::retired());
                    };
                    crate::agent_sandbox::relay_readiness_retry::verify_reconnect(client).await?;
                    lease.current().await?;
                }
                // Attach driver_permit, physical slot, and teardown guard directly
                // onto the Kubernetes RuntimeStream teardown so none drops before
                // the underlying exec/port-forward task finishes exiting. Tuple
                // fields drop in declaration order: driver_permit, physical, then
                // teardown_guard.
                let (closing_mark, teardown_guard) = slot.begin_stream_lifecycle();
                let stream = match self
                    .native_request_stream(
                        endpoint,
                        &request,
                        (driver_permit, slot.physical_handle(), teardown_guard),
                    )
                    .await
                {
                    Ok(stream) => stream,
                    Err(error) => {
                        // New-stream Pod admission can reject the captured
                        // incarnation before this lane ever has a connection.
                        // An authoritative rejection fences its other lanes too;
                        // capacity/transport failures stay local to this lane.
                        if matches!(&error, AdapterError::Rejected(_)) {
                            self.discard_native_incarnation(endpoint, &slot).await;
                        } else {
                            self.discard_native_slot(endpoint, &slot).await;
                        }
                        return Err(error);
                    }
                };
                let (sender, connection) =
                    hyper::client::conn::http1::handshake(TokioIo::new(stream))
                        .await
                        .map_err(|error| {
                            NativeHttpObservation::record_http_failure(&error);
                            crate::workspace_prepare_observation::native_transport();
                            unavailable("runtime HTTP handshake over Kubernetes failed")
                        })?;
                let mut retired = slot.cancellation();
                let driver_closing = closing_mark.clone_marker();
                let driver = tokio::spawn(async move {
                    tokio::pin!(connection);
                    tokio::select! { biased;
                        _ = retired.wait_for(|cancelled| *cancelled) => {},
                        _ = &mut connection => {},
                    }
                    drop(driver_closing);
                });
                lease.connection = Some(NativeConnection {
                    sender,
                    _closing: Some(closing_mark),
                    _driver: AbortOnDrop(driver),
                });
            }
            // A queued request must revalidate its scoped owner before sending.
            use native_pool::NativeHttpLane::{CloseAgent, Status};
            if matches!(lane, CloseAgent | Status) {
                match crate::owner_protocol::current_authority() {
                    Some(authority) => authority.check().await?,
                    None if lane == CloseAgent => return Err(native_pool::retired()),
                    None => {}
                }
            }
            lease.current().await?;
            Ok((lease, request))
        };
        tokio::select! { biased;
            _ = cancelled.wait_for(|cancelled| *cancelled) => Err(cancelled_exchange()),
            result = exchange => result,
        }
    }

    pub(super) async fn native_http_once(
        &self,
        endpoint: &RuntimeEndpoint,
        method: http::Method,
        url: url::Url,
        body: Vec<u8>,
        limit: usize,
        mut lease: NativeLease,
    ) -> crate::Result<NativeHttpResponse> {
        let sent = self
            .send_native_http(
                endpoint,
                method,
                url,
                body,
                limit,
                &lease.slot.binding.pod_uid,
                &mut lease
                    .connection
                    .as_mut()
                    .expect("checked-out connection")
                    .sender,
                false,
            )
            .await?;
        Ok(NativeHttpResponse {
            status: sent.status,
            bytes: sent.bytes,
            content_type: sent.content_type,
            desktop_state: sent.desktop_state,
            lease,
        })
    }

    // formal: blocked — HTTP and transport locks keep a request on the exclusive stream without reconnecting. | hosted::provider_transport::native_transport::tests::ownership_contention_tests::pinned_renewal::renewal_never_reconnects_after_its_challenge
    pub(super) async fn native_http_on_checked_out(
        &self,
        endpoint: &RuntimeEndpoint,
        lease: &mut NativeLease,
        url: url::Url,
        body: Vec<u8>,
        limit: usize,
        allow_readiness_wait: bool,
        authorize_send: impl FnOnce() -> crate::Result<()> + Send,
    ) -> crate::Result<(http::StatusCode, Vec<u8>)> {
        if allow_readiness_wait {
            lease.current().await?;
        } else {
            use futures_util::FutureExt;
            lease
                .current()
                .now_or_never()
                .ok_or_else(native_pool::retired)??;
        }
        let mut cancelled = lease.slot.cancellation();
        let cancellation = async {
            // Drop the watch read guard before the caller drops the stream.
            let _ = cancelled.wait_for(|cancelled| *cancelled).await;
        };
        let sender = &mut lease
            .connection
            .as_mut()
            .ok_or_else(native_pool::retired)?
            .sender;
        let sent = tokio::select! { biased;
            _ = cancellation => return Err(cancelled_exchange()),
            sent = async {
                if allow_readiness_wait {
                    sender.ready().await.map_err(|_| native_pool::retired())?;
                } else if !sender.is_ready() {
                    return Err(native_pool::retired());
                }
                authorize_send()?;
                self.send_native_http(
                    endpoint, http::Method::POST, url, body, limit,
                    &lease.slot.binding.pod_uid, sender, false,
                ).await
            } => sent?,
        };
        lease.current().await?;
        Ok((sent.status, sent.bytes))
    }
}

fn unavailable(message: &str) -> AdapterError {
    AdapterError::Unavailable(message.into())
}

#[cfg(test)]
#[path = "native_transport_tests.rs"]
pub(super) mod tests;

fn cancelled_exchange() -> AdapterError {
    crate::agent_sandbox::relay_readiness_retry::clear_marker();
    NativeHttpObservation::record_origin(SettlementFailure::AuthorityLost);
    native_pool::retired()
}
