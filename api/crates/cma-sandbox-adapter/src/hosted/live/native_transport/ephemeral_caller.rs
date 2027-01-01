//! Dedicated unpooled native HTTP exchange for long-running agent opens,
//! plus shared HTTP/1.1 request/response execution.
use crate::agent_sandbox::native::RuntimeWorkloadScope;
use bytes::Bytes;
pub(super) use crate::native_http_exchange::SentNativeHttp;
use crate::native_http_exchange::{drive_connection, read_native_response};
use http_body_util::Full;
use hyper_util::rt::TokioIo;
use tokio::sync::watch;

use super::super::native_pool::NativeHttpLane;
use super::super::*;
use super::{
    caller_witness, cancelled_exchange, record_http_failure, unavailable, NativeHttpObservation,
};
use crate::agent_sandbox::native::PodBinding;
use crate::owner_protocol::ReceiverSettlementFailure as SettlementFailure;

pub(in crate::hosted::live::provider_transport) struct EphemeralFence {
    identity: NativeRuntimeIdentity,
    binding: PodBinding,
    cancelled: std::sync::Weak<watch::Sender<bool>>,
}

pub(in crate::hosted::live::provider_transport) fn cancel_runtime(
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

pub(in crate::hosted::live::provider_transport) fn register_opening_attachment(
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

pub(in crate::hosted::live::provider_transport) fn cancel_all_incarnation(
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
    use crate::receiver_renewal::matches_renewal_pod;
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

    pub(in crate::hosted::live::provider_transport) async fn native_mutation_http(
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
        NativeHttpObservation::with_active(NativeHttpObservation::clear);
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
                            record_http_failure(&error);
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
        NativeHttpObservation::with_active(NativeHttpObservation::record_request_started);
        if is_challenge {
            crate::desktop_ownership::diagnostics::challenge_post_started();
        }
        let response = sender.try_send_request(request).await.map_err(|error| {
            // Hyper returns the request when it never started serializing it.
            if let (None, Some(witness)) = (error.message(), witness) {
                witness.observe(pod_uid, error.error());
            }
            record_http_failure(error.error());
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
        NativeHttpObservation::with_active(|observation| {
            observation.record_status(status.as_u16())
        });
        read_native_response(
            response,
            endpoint.expects_mutation_response(),
            endpoint.accept().is_some(),
            limit,
            |error| {
                record_http_failure(error);
                crate::workspace_prepare_observation::native_transport();
                unavailable("runtime HTTP body over Kubernetes failed")
            },
            || AdapterError::Rejected("runtime HTTP response exceeds the size limit".into()),
        )
        .await
    }
}
