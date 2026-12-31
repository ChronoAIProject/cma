//! Dedicated unpooled native HTTP exchange for long-running agent opens,
//! plus shared HTTP/1.1 request/response execution.
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use tokio::sync::watch;

use super::super::native_pool::NativeHttpLane;
use super::super::*;
use super::{
    caller_witness, cancelled_exchange, unavailable, NativeHttpObservation, HTTP_OBSERVATION,
};
use crate::agent_sandbox::PodBinding;
use crate::owner_protocol::ReceiverSettlementFailure as SettlementFailure;

pub(in crate::hosted::provider_transport) struct EphemeralFence {
    identity: NativeRuntimeIdentity,
    binding: PodBinding,
    cancelled: std::sync::Weak<watch::Sender<bool>>,
}

pub(in crate::hosted::provider_transport) fn cancel_runtime(
    state: &mut TransportState,
    sessions: &native_pool::session::PhysicalSessionGate,
    handle: &RuntimeHandle,
) {
    state.native_http.retain(|(runtime, _), slot| {
        if runtime == handle {
            slot.mark_removed();
            slot.cancel();
            false
        } else {
            true
        }
    });
    if let Some(fences) = state.native_ephemeral.remove(handle) {
        for fence in fences {
            if let Some(cancelled) = fence.cancelled.upgrade() {
                cancelled.send_replace(true);
            }
        }
    }
    if let Some(openings) = state.opening_attachments.remove(handle) {
        for opening in openings {
            if let Some(cancelled) = opening.upgrade() {
                cancelled.send_replace(true);
            }
        }
    }
    sessions.notify_waiters();
}

pub(in crate::hosted::provider_transport) fn register_opening_attachment(
    state: &mut TransportState,
    handle: &RuntimeHandle,
) -> (Arc<watch::Sender<bool>>, watch::Receiver<bool>) {
    let tx = Arc::new(watch::channel(false).0);
    let rx = tx.subscribe();
    let entries = state.opening_attachments.entry(handle.clone()).or_default();
    entries.retain(|entry| entry.strong_count() > 0);
    entries.push(Arc::downgrade(&tx));
    (tx, rx)
}

pub(in crate::hosted::provider_transport) fn cancel_all_incarnation(
    state: &mut TransportState,
    sessions: &native_pool::session::PhysicalSessionGate,
    handle: &RuntimeHandle,
    identity: &NativeRuntimeIdentity,
    binding: &PodBinding,
) {
    cancel_incarnation_excluding(state, sessions, handle, identity, binding, None);
}

fn cancel_incarnation_excluding(
    state: &mut TransportState,
    sessions: &native_pool::session::PhysicalSessionGate,
    handle: &RuntimeHandle,
    identity: &NativeRuntimeIdentity,
    binding: &PodBinding,
    exclude: Option<&Arc<watch::Sender<bool>>>,
) {
    use cma_sandbox_adapter::receiver_renewal::matches_renewal_pod;
    let rejected = native_pool::renewal_pod(handle, identity, binding);
    state.native_http.retain(|(runtime, _), slot| {
        if matches_renewal_pod(
            rejected,
            native_pool::renewal_pod(runtime, &slot.identity, &slot.binding),
        ) {
            slot.mark_removed();
            slot.cancel();
            false
        } else {
            true
        }
    });
    if let Some(fences) = state.native_ephemeral.get_mut(handle) {
        fences.retain(|fence| {
            let Some(cancelled) = fence.cancelled.upgrade() else {
                return false;
            };
            if matches_renewal_pod(
                rejected,
                native_pool::renewal_pod(handle, &fence.identity, &fence.binding),
            ) {
                if exclude.is_none_or(|skip| !Arc::ptr_eq(&cancelled, skip)) {
                    cancelled.send_replace(true);
                }
                false
            } else {
                true
            }
        });
        if fences.is_empty() {
            state.native_ephemeral.remove(handle);
        }
    }
    sessions.notify_waiters();
}

pub(super) struct SentNativeHttp {
    pub(super) status: http::StatusCode,
    pub(super) bytes: Vec<u8>,
    pub(super) content_type: Option<http::HeaderValue>,
    pub(super) desktop_state: Option<&'static str>,
}

struct OpenControlGuard {
    active: Arc<std::sync::Mutex<std::collections::BTreeSet<RuntimeHandle>>>,
    handle: RuntimeHandle,
}
impl Drop for OpenControlGuard {
    fn drop(&mut self) {
        self.active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.handle);
    }
}

impl ProviderHostedControlTransport {
    async fn try_claim_warm_control_for_open(
        &self,
        endpoint: &RuntimeEndpoint,
    ) -> Option<OpenControlGuard> {
        let (handle, _) = endpoint.native_binding()?;
        let state = self.state.lock().await;
        if !native_pool::state_matches_endpoint(&state, endpoint) {
            return None;
        }
        let slot = state
            .native_http
            .get(&(handle.clone(), NativeHttpLane::Control))?;
        if !slot.has_idle_live_connection() {
            return None;
        }
        let active = state.open_control_active.clone();
        let inserted = active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(handle.clone());
        inserted.then(|| OpenControlGuard {
            active,
            handle: handle.clone(),
        })
    }

    pub(in crate::hosted::provider_transport) async fn native_mutation_http(
        &self,
        endpoint: &RuntimeEndpoint,
        url: url::Url,
        body: Vec<u8>,
        limit: usize,
        policy: (NativeHttpLane, RuntimeWorkloadClass),
        ephemeral: bool,
    ) -> crate::Result<(http::StatusCode, Vec<u8>)> {
        if ephemeral {
            if let Some(_guard) = self.try_claim_warm_control_for_open(endpoint).await {
                let reply = self
                    .native_http_for(
                        endpoint,
                        http::Method::POST,
                        url,
                        body,
                        limit,
                        (NativeHttpLane::Control, policy.1),
                    )
                    .await?;
                let status = reply.status;
                return Ok((status, reply.recycle().await?));
            }
            return self
                .native_http_ephemeral(endpoint, http::Method::POST, url, body, limit, policy.1)
                .await;
        }
        let reply = self
            .native_http_for(endpoint, http::Method::POST, url, body, limit, policy)
            .await?;
        let status = reply.status;
        Ok((status, reply.recycle().await?))
    }

    async fn native_http_ephemeral(
        &self,
        endpoint: &RuntimeEndpoint,
        method: http::Method,
        url: url::Url,
        body: Vec<u8>,
        limit: usize,
        class: RuntimeWorkloadClass,
    ) -> crate::Result<(http::StatusCode, Vec<u8>)> {
        let Some((handle, binding)) = endpoint.native_binding() else {
            return Err(native_pool::retired());
        };
        let Some(expected) = endpoint.native_identity() else {
            return Err(native_pool::retired());
        };
        let _ = HTTP_OBSERVATION.try_with(|observation| observation.clear());
        let (cancel_tx, mut cancelled) = {
            let mut state = self.state.lock().await;
            if !native_pool::state_matches_endpoint(&state, endpoint) {
                return Err(native_pool::retired());
            }
            let tx = Arc::new(watch::channel(false).0);
            let rx = tx.subscribe();
            let fences = state.native_ephemeral.entry(handle.clone()).or_default();
            fences.retain(|fence| fence.cancelled.strong_count() > 0);
            fences.push(EphemeralFence {
                identity: expected.clone(),
                binding: binding.clone(),
                cancelled: Arc::downgrade(&tx),
            });
            (tx, rx)
        };
        let class = class.effective();
        let exchange = async {
            // Acquire a shared physical slot first, then request permit without
            // holding either resource while waiting for the other.
            let (session, permit) = loop {
                let session = self.acquire_ephemeral_session(endpoint, class).await?;
                if let Some(permit) = self.runtime_capacity.try_acquire_open_request(class) {
                    break (session, permit);
                }
                drop(session);
                let _waiting = self.native_sessions.enter_ephemeral_wait();
                self.runtime_capacity
                    .wait_open_request_available(class)
                    .await
                    .inspect_err(|_| {
                        NativeHttpObservation::record_origin(SettlementFailure::Unavailable);
                    })?;
            };
            if !native_pool::state_matches_endpoint(&*self.state.lock().await, endpoint) {
                return Err(native_pool::retired());
            }
            // Transfer EphemeralSessionGuard (holding PhysicalSlot) onto the
            // Kubernetes RuntimeStream teardown so the physical slot is never
            // released before the underlying exec/port-forward task exits.
            let exiting = session.exiting_handle();
            let (teardown_tx, teardown_rx) = tokio::sync::oneshot::channel::<()>();
            let result = async {
                let _mark_exiting = native_pool::session::MarkExitingOnDrop(exiting);
                let stream = match self
                    .native_request_stream(endpoint, &permit, (session, teardown_tx))
                    .await
                {
                    Ok(stream) => stream,
                    Err(error) => {
                        if matches!(&error, AdapterError::Rejected(_)) {
                            let mut state = self.state.lock().await;
                            cancel_incarnation_excluding(
                                &mut state,
                                &self.native_sessions,
                                handle,
                                expected,
                                binding,
                                Some(&cancel_tx),
                            );
                        }
                        return Err(error);
                    }
                };
                let (mut sender, connection) =
                    hyper::client::conn::http1::handshake(TokioIo::new(stream))
                        .await
                        .map_err(|error| {
                            NativeHttpObservation::record_http_failure(&error);
                            crate::workspace_prepare_observation::native_transport();
                            unavailable("runtime HTTP handshake over Kubernetes failed")
                        })?;
                if !native_pool::state_matches_endpoint(&*self.state.lock().await, endpoint) {
                    return Err(native_pool::retired());
                }
                let sent = drive_connection(
                    connection,
                    self.send_native_http(
                        endpoint,
                        method,
                        url,
                        body,
                        limit,
                        &binding.pod_uid,
                        &mut sender,
                        true,
                    ),
                )
                .await?;
                drop(sender);
                Ok(sent)
            }
            .await;
            // Wait for RuntimeStream teardown and slot release before returning.
            // If this exchange is cancelled externally, the spawned teardown
            // task still holds `session` until K8s stream teardown completes.
            let _ = teardown_rx.await;
            let sent = result?;
            if !native_pool::state_matches_endpoint(&*self.state.lock().await, endpoint) {
                return Err(native_pool::retired());
            }
            Ok((sent.status, sent.bytes))
        };
        let cancellation = async {
            let _ = cancelled.wait_for(|cancelled| *cancelled).await;
        };
        let result = tokio::select! { biased;
            _ = cancellation => Err(cancelled_exchange()),
            result = exchange => result,
        };
        cancel_tx.send_replace(true);
        result
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn send_native_http(
        &self,
        endpoint: &RuntimeEndpoint,
        method: http::Method,
        url: url::Url,
        body: Vec<u8>,
        limit: usize,
        pod_uid: &str,
        sender: &mut hyper::client::conn::http1::SendRequest<Full<Bytes>>,
        close_connection: bool,
    ) -> crate::Result<SentNativeHttp> {
        let is_challenge = method == http::Method::POST
            && url.path().ends_with("/runtime/desktop/ownership/challenge");
        let (name, token) = self.auth_header(endpoint);
        let mut token = http::HeaderValue::from_str(token).map_err(|_| {
            NativeHttpObservation::record_origin(SettlementFailure::Invalid);
            AdapterError::Rejected("runtime token is not a valid header".into())
        })?;
        token.set_sensitive(true);
        let body = Bytes::from(body);
        let witness = caller_witness::capture(&method, url.path(), &body);
        let mut request = http::Request::builder()
            .method(method)
            .uri(&url[url::Position::BeforePath..])
            .header(
                http::header::HOST,
                &url[url::Position::BeforeHost..url::Position::AfterPort],
            )
            .header(http::header::CONTENT_TYPE, "application/json")
            .header(
                http::header::ACCEPT,
                endpoint.accept().map_or_else(
                    || {
                        format!(
                            "{}, {}, {}, {}, {}, {}",
                            crate::wire::AGENT_RESOURCES_STATUS_MEDIA_TYPE,
                            crate::wire::AGENT_COMPUTER_STATUS_MEDIA_TYPE,
                            crate::wire::AGENT_PROCESS_RESTART_STATUS_MEDIA_TYPE,
                            crate::wire::AGENT_SKILL_UPGRADE_STATUS_MEDIA_TYPE,
                            crate::wire::GITHUB_CREDENTIAL_ROUTE_STATUS_MEDIA_TYPE,
                            crate::wire::GITHUB_REPOSITORY_SCOPE_STATUS_MEDIA_TYPE,
                        )
                    },
                    str::to_owned,
                ),
            )
            .header(name, token);
        if endpoint.startup_receiver() {
            use cma_runtime_wire::owner_protocol::{
                SANDBOX_STARTUP_RECEIVER_HEADER, SANDBOX_STARTUP_RECEIVER_OPT_IN,
            };
            request = request.header(
                SANDBOX_STARTUP_RECEIVER_HEADER,
                SANDBOX_STARTUP_RECEIVER_OPT_IN,
            );
        }
        if let Some((name, owner)) = endpoint.sandbox_owner() {
            request = request.header(name, owner);
        } else if let Some(owner) = crate::owner_protocol::current_header()? {
            request = request.header(crate::owner_protocol::OWNER_HEADER, owner);
        }
        if close_connection {
            request = request.header(http::header::CONNECTION, "close");
        }
        let request = request.body(Full::new(body)).map_err(|_| {
            NativeHttpObservation::record_origin(SettlementFailure::Invalid);
            AdapterError::Rejected("runtime HTTP request is invalid".into())
        })?;
        // One attempt to this fenced Pod. An ambiguous response must never cause
        // an implicit second mutation, or rediscovery/replay on a replacement Pod.
        let _ = HTTP_OBSERVATION.try_with(|observation| observation.record_request_started());
        if is_challenge {
            crate::desktop_ownership::diagnostics::challenge_post_started();
        }
        let response = sender.try_send_request(request).await.map_err(|error| {
            // Hyper returns the request when it never started serializing it.
            if let (None, Some(witness)) = (error.message(), witness) {
                witness.observe(pod_uid, error.error());
            }
            NativeHttpObservation::record_http_failure(error.error());
            crate::workspace_prepare_observation::native_transport();
            unavailable("runtime HTTP exchange over Kubernetes failed")
        })?;
        let status = response.status();
        if is_challenge {
            crate::desktop_ownership::diagnostics::challenge_post_response(
                status,
                response.headers(),
            );
        }
        let _ = HTTP_OBSERVATION.try_with(|observation| observation.record_status(status.as_u16()));
        if !status.is_success() && !endpoint.expects_mutation_response() {
            let desktop_state = if status == http::StatusCode::SERVICE_UNAVAILABLE {
                crate::desktop_ownership::wire::desktop_refusal_state(response.headers())
            } else {
                None
            };
            // An error body may echo request credentials. Keep only the bounded
            // status and desktop state for refusal classification.
            return Ok(SentNativeHttp {
                status,
                bytes: Vec::new(),
                content_type: None,
                desktop_state,
            });
        }
        // Only the mutation decoder needs error bodies. Its allowlisted
        // fields are interpreted separately from untrusted diagnostic detail.
        let limit = if status.is_success() {
            limit
        } else {
            limit.min(crate::hosted::provider_http::MUTATION_REFUSAL_BYTES)
        };
        if response
            .headers()
            .get(http::header::CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok())
            .is_some_and(|length| length > limit as u64)
        {
            NativeHttpObservation::record_oversized();
            return Err(AdapterError::Rejected(
                "runtime HTTP response exceeds the size limit".into(),
            ));
        }
        let content_type = endpoint
            .accept()
            .and_then(|_| response.headers().get(http::header::CONTENT_TYPE).cloned());
        let mut body = response.into_body();
        let mut bytes = Vec::new();
        while let Some(frame) = body.frame().await {
            let frame = frame.map_err(|error| {
                NativeHttpObservation::record_http_failure(&error);
                crate::workspace_prepare_observation::native_transport();
                unavailable("runtime HTTP body over Kubernetes failed")
            })?;
            if let Some(data) = frame.data_ref() {
                if data.len() > limit.saturating_sub(bytes.len()) {
                    NativeHttpObservation::record_oversized();
                    return Err(AdapterError::Rejected(
                        "runtime HTTP response exceeds the size limit".into(),
                    ));
                }
                bytes.extend_from_slice(data);
            }
        }
        Ok(SentNativeHttp {
            status,
            bytes,
            content_type,
            desktop_state: None,
        })
    }
}

async fn drive_connection<C, F, T>(connection: C, operation: F) -> T
where
    C: std::future::Future,
    F: std::future::Future<Output = T>,
{
    use std::task::Poll;

    tokio::pin!(connection);
    tokio::pin!(operation);
    let mut connection_done = false;
    std::future::poll_fn(|cx| {
        if !connection_done && connection.as_mut().poll(cx).is_ready() {
            connection_done = true;
        }
        if let Poll::Ready(output) = operation.as_mut().poll(cx) {
            return Poll::Ready(output);
        }
        if !connection_done && connection.as_mut().poll(cx).is_ready() {
            connection_done = true;
            if let Poll::Ready(output) = operation.as_mut().poll(cx) {
                return Poll::Ready(output);
            }
        }
        Poll::Pending
    })
    .await
}
