//! Retain streams, never resource authority. Checkout always precedes a fresh Pod proof.
use crate::agent_sandbox::RuntimeWorkloadScope;
use super::*;
use crate::agent_sandbox::PodBinding;
use cma_sandbox_adapter::receiver_renewal::{RenewalPod, RenewalPodIp};
use cma_sandbox_adapter::hosted_native_session_admission_policy::{idle_sibling_admitted, IdleSiblingObservation};
use cma_sandbox_adapter::hosted_provider_receiver_selection_policy::{native_identity_matches, NativeIdentity};
use std::sync::Mutex as StdMutex;
use tokio::sync::{watch, OwnedMutexGuard};

#[path = "native_http_pool/gate_caller.rs"]
mod gate;
#[path = "native_http_pool/session_caller.rs"]
pub(super) mod session;
pub(super) use cma_sandbox_adapter::hosted_native_http_telemetry as telemetry;
use telemetry::{Gauge, Outcome};

#[cfg(test)]
pub(super) const MAX_HTTP_SESSIONS: usize =
    crate::agent_sandbox::RuntimeCapacityConfig::NATIVE_HTTP_SESSION_LIMIT;
pub(super) const HTTP_IDLE_TTL: Duration = Duration::from_secs(60);

pub(super) use cma_sandbox_adapter::hosted_native_http_lane::NativeHttpLane;

pub(super) struct AbortOnDrop(pub tokio::task::JoinHandle<()>);
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub(super) struct NativeConnection {
    pub sender: hyper::client::conn::http1::SendRequest<http_body_util::Full<bytes::Bytes>>,
    pub _closing: Option<session::MarkPooledClosingOnDrop>,
    pub _driver: AbortOnDrop,
}

pub(super) struct NativeHttpSlot {
    lane: StdMutex<NativeHttpLane>,
    pub identity: NativeRuntimeIdentity,
    pub binding: PodBinding,
    connection: Arc<Mutex<Option<NativeConnection>>>,
    pub(super) driver_slot: Arc<tokio::sync::Semaphore>,
    cancelled: watch::Sender<bool>,
    idle_timer: StdMutex<Option<AbortOnDrop>>,
    last_used: StdMutex<std::time::Instant>,
    telemetry: Arc<telemetry::Pool>,
    _slot: telemetry::Guard,
    cached: StdMutex<Option<telemetry::Guard>>,
    physical: Arc<session::PhysicalSlot>,
    in_pool: Arc<std::sync::atomic::AtomicBool>,
    checked_out: Arc<std::sync::atomic::AtomicBool>,
}

impl NativeHttpSlot {
    pub(super) fn new(
        lane: NativeHttpLane,
        identity: NativeRuntimeIdentity,
        binding: PodBinding,
        telemetry: Arc<telemetry::Pool>,
        allocation: (
            Arc<session::PhysicalSlot>,
            Arc<std::sync::atomic::AtomicBool>,
            Arc<std::sync::atomic::AtomicBool>,
        ),
    ) -> Arc<Self> {
        let (physical, in_pool, checked_out) = allocation;
        Arc::new(Self {
            lane: StdMutex::new(lane),
            identity,
            binding,
            connection: Arc::new(Mutex::new(None)),
            driver_slot: Arc::new(tokio::sync::Semaphore::new(1)),
            cancelled: watch::channel(false).0,
            idle_timer: StdMutex::new(None),
            last_used: StdMutex::new(std::time::Instant::now()),
            _slot: telemetry.guard(Gauge::Slots),
            telemetry,
            cached: StdMutex::new(None),
            physical,
            in_pool,
            checked_out,
        })
    }

    pub(super) fn lane(&self) -> NativeHttpLane {
        *self.lane.lock().unwrap()
    }

    pub(super) fn set_lane(&self, lane: NativeHttpLane) {
        *self.lane.lock().unwrap() = lane;
    }

    pub(super) fn cancel_idle_timer(&self) {
        self.idle_timer.lock().unwrap().take();
    }

    pub fn cancel(&self) {
        self.cancelled.send_replace(true);
        self.idle_timer.lock().unwrap().take();
    }

    pub(super) fn is_checked_out(&self) -> bool {
        self.checked_out.load(std::sync::atomic::Ordering::Acquire)
    }

    pub(super) fn mark_removed(&self) {
        self.in_pool
            .store(false, std::sync::atomic::Ordering::Release);
    }

    pub(super) fn physical_id(&self) -> u64 {
        self.physical.id()
    }

    pub(super) fn physical_handle(&self) -> Arc<session::PhysicalSlot> {
        self.physical.clone()
    }

    pub(super) fn begin_stream_lifecycle(
        &self,
    ) -> (
        session::MarkPooledClosingOnDrop,
        session::PooledStreamTeardownGuard,
    ) {
        session::begin_pooled_stream_lifecycle(&self.physical)
    }

    pub fn cancellation(&self) -> watch::Receiver<bool> {
        self.cancelled.subscribe()
    }

    pub(in crate::hosted::provider_transport) fn wake_handle(&self) -> Arc<tokio::sync::Notify> {
        self.physical.wake_handle()
    }

    pub(super) fn reusable_for(&self, lane: NativeHttpLane) -> bool {
        reusable_binding_for(lane, &self.identity, &self.binding)
    }

    fn reusable(&self) -> bool {
        self.reusable_for(self.lane())
    }

    pub(super) fn has_idle_live_connection(&self) -> bool {
        !self.is_checked_out()
            && self
                .connection
                .try_lock()
                .ok()
                .is_some_and(|g| g.as_ref().is_some_and(|c| !c.sender.is_closed()))
    }
}

impl Drop for NativeHttpSlot {
    fn drop(&mut self) {
        self.mark_removed();
        self.cancel();
        self.cached.lock().unwrap().take();
    }
}

/// The connection leaves the cache before any await that can send/read bytes.
/// Cancellation or any error drops this guard and aborts its owning exec task.
pub(super) struct NativeLease {
    pub connection: Option<NativeConnection>,
    _busy: Option<telemetry::Guard>,
    pub slot: Arc<NativeHttpSlot>,
    handle: RuntimeHandle,
    state: Arc<Mutex<TransportState>>,
    checkout: OwnedMutexGuard<Option<NativeConnection>>,
    _checked_out: session::CheckedOutGuard,
    _wake: session::NotifyOnDrop,
}

impl NativeLease {
    pub async fn current(&self) -> crate::Result<()> {
        let state = self.state.lock().await;
        if identity(&state, &self.handle) != self.slot.identity || *self.slot.cancelled.borrow() {
            return Err(retired());
        }
        Ok(())
    }

    pub async fn recycle(self) -> crate::Result<()> {
        self.recycle_with_idle_ttl(HTTP_IDLE_TTL).await
    }

    pub async fn recycle_with_idle_ttl(mut self, idle_ttl: Duration) -> crate::Result<()> {
        self.current().await?;
        if !self.slot.reusable()
            || self
                .connection
                .as_ref()
                .is_none_or(|connection| connection.sender.is_closed())
        {
            return Ok(());
        }
        let state = self.state.lock().await;
        let lane = self.slot.lane();
        if identity(&state, &self.handle) != self.slot.identity
            || !state
                .native_http
                .get(&(self.handle.clone(), lane))
                .is_some_and(|slot| Arc::ptr_eq(slot, &self.slot))
        {
            return Err(retired());
        }
        *self.checkout = self.connection.take();
        self._busy.take();
        *self.slot.cached.lock().unwrap() =
            Some(self.slot.telemetry.guard(Gauge::CachedConnections));
        *self.slot.last_used.lock().unwrap() = std::time::Instant::now();
        let weak_state = Arc::downgrade(&self.state);
        let weak_slot = Arc::downgrade(&self.slot);
        let key = (self.handle.clone(), lane);
        *self.slot.idle_timer.lock().unwrap() = Some(AbortOnDrop(tokio::spawn(async move {
            tokio::time::sleep(idle_ttl).await;
            let (Some(state), Some(slot)) = (weak_state.upgrade(), weak_slot.upgrade()) else {
                return;
            };
            let mut state = state.lock().await;
            // A checked-out/queued operation cannot lose its entry to an idle timer.
            if slot.connection.try_lock().is_ok()
                && state
                    .native_http
                    .get(&key)
                    .is_some_and(|current| Arc::ptr_eq(current, &slot))
            {
                state.native_http.remove(&key);
                slot.mark_removed();
                slot.cancel();
                let wake = slot.wake_handle();
                drop(slot);
                wake.notify_waiters();
            }
        })));
        Ok(())
    }
}

impl ProviderHostedControlTransport {
    pub(super) async fn native_endpoint_state(
        &self,
        handle: &RuntimeHandle,
    ) -> (NativeRuntimeIdentity, Option<PodBinding>) {
        self.native_endpoint_state_for(handle, NativeHttpLane::Control)
            .await
    }

    // formal: blocked — Use an eligible sibling only as a routing hint. | Tokio lock, native pool map and slot observations | Preserve the lazy slot-read order and the checked complete sibling condition before using a hint. | hosted::provider_transport::native_transport::tests::ownership_contention_tests::ownership_borrows_idle_status_stream_without_losing_it_to_control
    pub(super) async fn native_endpoint_state_for(
        &self,
        handle: &RuntimeHandle,
        lane: NativeHttpLane,
    ) -> (NativeRuntimeIdentity, Option<PodBinding>) {
        let state = self.state.lock().await;
        let identity = identity(&state, handle);
        // This is only a routing hint. The exclusive checkout freshly observes
        // and compares the complete Pod incarnation before every reused send.
        let renewal_active = state.has_ownership_renewal(handle);
        let hint = state
            .native_http
            .get(&(handle.clone(), lane))
            .filter(|slot| slot.identity == identity && slot.reusable())
            .or_else(|| {
                state
                    .native_http
                    .iter()
                    .find_map(|((runtime, other), slot)| {
                        idle_sibling_candidate(
                            handle, lane, &identity, None, renewal_active,
                            runtime, *other, slot,
                        )
                        .then_some(slot)
                    })
            })
            .map(|slot| slot.binding.clone());
        (identity, hint)
    }

    pub(super) async fn native_slot(
        &self,
        endpoint: &RuntimeEndpoint,
    ) -> crate::Result<Arc<NativeHttpSlot>> {
        self.native_slot_for(endpoint, NativeHttpLane::Control)
            .await
    }

    pub(super) async fn native_slot_for(
        &self,
        endpoint: &RuntimeEndpoint,
        lane: NativeHttpLane,
    ) -> crate::Result<Arc<NativeHttpSlot>> {
        self.native_slot_for_class(endpoint, lane, RuntimeWorkloadClass::Ordinary.effective())
            .await
    }

    pub(super) fn pool_telemetry(&self, state: &mut TransportState) -> Arc<telemetry::Pool> {
        state
            .native_http_telemetry
            .get_or_insert_with(|| {
                telemetry::Pool::metrics(
                    matches!(self.client, RuntimeDiscovery::AgentSandbox(_)),
                    self.native_sessions.limit,
                    crate::agent_sandbox::RuntimeCapacityConfig::effective_session_reserve(
                        self.runtime_capacity.config().native_http_session_reserve,
                    ),
                )
            })
            .clone()
    }

    pub(super) async fn native_checkout(
        &self,
        endpoint: &RuntimeEndpoint,
        slot: Arc<NativeHttpSlot>,
    ) -> crate::Result<NativeLease> {
        let waiting = std::time::Instant::now();
        let mut observation = slot.telemetry.waiting(slot.lane());
        let mut checkout = crate::binding_diagnostics::measure(
            crate::binding_diagnostics::Stage::TransportWait,
            slot.connection.clone().lock_owned(),
            |_| crate::binding_diagnostics::Outcome::Complete,
        )
        .await;
        slot.cached.lock().unwrap().take();
        let busy = observation.acquired();
        let wait_ms = u64::try_from(waiting.elapsed().as_millis()).unwrap_or(u64::MAX);
        slot.idle_timer.lock().unwrap().take();
        let wake = slot.wake_handle();
        let checked_out = session::CheckedOutGuard::acquire(slot.checked_out.clone());
        let lease = NativeLease {
            connection: checkout.take(),
            slot,
            handle: endpoint.native_binding().ok_or_else(retired)?.0.clone(),
            state: self.state.clone(),
            checkout,
            _busy: Some(busy),
            _checked_out: checked_out,
            _wake: session::NotifyOnDrop(wake),
        };
        lease
            .current()
            .await
            .inspect_err(|_| observation.finish(Outcome::Retired))?;
        let reused_connection = lease
            .connection
            .as_ref()
            .is_some_and(|connection| !connection.sender.is_closed());
        observation.finish(if reused_connection {
            Outcome::Reused
        } else {
            Outcome::Fresh
        });
        // Retain only bounded identity/timing metadata, never requests, headers,
        // tokens or runtime responses. Suppress uncontended sub-millisecond reuse.
        if wait_ms > 0 || !reused_connection {
            tracing::info!(
                runtime_id = lease.handle.as_str(),
                lane = ?lease.slot.lane(),
                wait_ms,
                reused_connection,
                "Native runtime HTTP connection checked out"
            );
        }
        Ok(lease)
    }

    pub(super) async fn discard_native_slot(
        &self,
        endpoint: &RuntimeEndpoint,
        slot: &Arc<NativeHttpSlot>,
    ) {
        let Some((handle, _)) = endpoint.native_binding() else {
            return;
        };
        let mut state = self.state.lock().await;
        let key = (handle.clone(), slot.lane());
        if state
            .native_http
            .get(&key)
            .is_some_and(|current| Arc::ptr_eq(current, slot))
        {
            if let Some(removed) = state.native_http.remove(&key) {
                removed.mark_removed();
                removed.cancel();
            }
            self.native_sessions.notify_waiters();
        }
    }

    /// A fresh Pod proof rejected this captured incarnation. Invalidate every
    /// request lane for it, but never slots installed for a newer Pod/epoch.
    pub(super) async fn discard_native_incarnation(
        &self,
        endpoint: &RuntimeEndpoint,
        observed: &Arc<NativeHttpSlot>,
    ) {
        let Some((handle, _)) = endpoint.native_binding() else {
            return;
        };
        let mut state = self.state.lock().await;
        // Publishing cancellation wakes the caller's biased select. Acquire the
        // guard first so it cannot drop this future before sibling lanes are
        // fenced; all cancellation below must remain synchronous.
        cancel_incarnation(&mut state, &self.native_sessions, handle, observed);
    }
}

pub(super) fn reusable_binding_for(
    lane: NativeHttpLane,
    identity: &NativeRuntimeIdentity,
    binding: &PodBinding,
) -> bool {
    cma_sandbox_adapter::receiver_renewal::reusable_native_binding(
        lane == NativeHttpLane::Ownership,
        identity.sandbox_id.is_some(),
        identity.request_sha256.is_some(),
        binding.runtime_container_id.as_deref().map(str::len),
        binding.runtime_restart_count,
    )
}

pub(super) fn busy_slot(slot: &Arc<NativeHttpSlot>) -> bool {
    Arc::strong_count(slot) > 1 || slot.connection.try_lock().is_err()
}

fn cancel_incarnation(
    state: &mut TransportState,
    sessions: &session::PhysicalSessionGate,
    handle: &RuntimeHandle,
    observed: &Arc<NativeHttpSlot>,
) {
    observed.cancel();
    native_transport::ephemeral::cancel_all_incarnation(
        state,
        sessions,
        handle,
        &observed.identity,
        &observed.binding,
    );
}

fn identity(state: &TransportState, handle: &RuntimeHandle) -> NativeRuntimeIdentity {
    let bound = state.bindings.get(handle);
    NativeRuntimeIdentity {
        epoch: state.runtime_epochs.get(handle).copied().unwrap_or(0),
        sandbox_id: bound.map(|binding| binding.sandbox_id.clone()),
        request_sha256: bound.and_then(|binding| binding.request_sha256.clone()),
    }
}

// formal: blocked — Observe the complete original candidate in order. | Native lane and slot state, optional Pod binding and atomic observations | Skip each subsequent read if an earlier field refused; use the checked full condition for the final candidate. | hosted::provider_transport::native_transport::tests::ownership_contention_tests::ownership_borrows_idle_status_stream_without_losing_it_to_control
fn idle_sibling_candidate(
    handle: &RuntimeHandle,
    lane: NativeHttpLane,
    expected: &NativeRuntimeIdentity,
    binding: Option<&PodBinding>,
    renewal_active: bool,
    runtime: &RuntimeHandle,
    other: NativeHttpLane,
    slot: &Arc<NativeHttpSlot>,
) -> bool {
    let same_runtime = runtime == handle;
    let can_borrow = same_runtime.then(|| lane.can_borrow_idle_connection_from(other, renewal_active));
    let same_identity = can_borrow.filter(|allowed| *allowed).map(|_| slot.identity == *expected);
    let same_binding = same_identity.filter(|same| *same).map(|_| {
        binding.is_none_or(|required| slot.binding == *required)
    });
    let reusable = same_binding.filter(|same| *same).map(|_| slot.reusable_for(lane));
    let idle = reusable.filter(|allowed| *allowed).map(|_| !busy_slot(slot));
    let live_connection = idle.filter(|idle| *idle).map(|_| slot.has_idle_live_connection());
    idle_sibling_admitted(IdleSiblingObservation {
        same_runtime,
        can_borrow,
        same_identity,
        same_binding,
        reusable,
        idle,
        live_connection,
    })
}

// formal: no decision — Borrow the original epoch, Sandbox and request digest.
fn native_identity_fields(value: &NativeRuntimeIdentity) -> NativeIdentity<'_> {
    NativeIdentity { epoch: value.epoch, sandbox: value.sandbox_id.as_deref(), request_digest: value.request_sha256.as_deref() }
}

// formal: blocked — Compare the original bound endpoint to the captured transport state. | State map and typed endpoint | Supply every native identity field to the exact checked comparison when a native binding and identity are present. | hosted::provider_transport::native_transport::tests::open_overlap_tests::receiver::held_receiver_rejects_other_authority_agent_endpoint_and_transport_before_bytes
pub(super) fn state_matches_endpoint(state: &TransportState, endpoint: &RuntimeEndpoint) -> bool {
    match (endpoint.native_binding(), endpoint.native_identity()) {
        (Some((handle, _)), Some(expected)) => native_identity_matches(native_identity_fields(&identity(state, handle)), native_identity_fields(expected)),
        _ => true,
    }
}

// formal: blocked — Convert standard-library IP addresses into exact family and bits for the Pod comparison. | receiver_renewal::matches_renewal_pod
pub(super) fn renewal_pod<'a>(
    handle: &'a RuntimeHandle,
    identity: &'a NativeRuntimeIdentity,
    pod: &'a PodBinding,
) -> RenewalPod<'a> {
    RenewalPod {
        handle: handle.as_str(),
        transport_epoch: identity.epoch,
        transport_sandbox_id: identity.sandbox_id.as_deref(),
        request_digest: identity.request_sha256.as_deref(),
        sandbox_name: &pod.sandbox_name,
        sandbox_uid: &pod.sandbox_uid,
        pod_name: &pod.pod_name,
        pod_uid: &pod.pod_uid,
        ip: match pod.pod_ip {
            std::net::IpAddr::V4(ip) => RenewalPodIp::V4(ip.to_bits()),
            std::net::IpAddr::V6(ip) => RenewalPodIp::V6(ip.to_bits()),
        },
        generation: pod.runtime_generation,
        container_id: pod.runtime_container_id.as_deref(),
        restart_count: pod.runtime_restart_count,
    }
}

/// Independent state for one revoke after the original link state is gone or rebound.
/// It carries only the endpoint's captured identity, so the slot identity
/// check and the Pod open fences still bind the request to that incarnation.
pub(super) fn revoke_state(endpoint: &RuntimeEndpoint) -> Option<TransportState> {
    let (handle, _) = endpoint.native_binding()?;
    let captured = endpoint.native_identity()?;
    let mut state = TransportState::default();
    state.runtime_epochs.insert(handle.clone(), captured.epoch);
    if let Some(sandbox_id) = &captured.sandbox_id {
        state.bindings.insert(
            handle.clone(),
            BoundRuntime {
                sandbox_id: sandbox_id.clone(),
                request_sha256: captured.request_sha256.clone(),
                #[cfg(test)]
                store: None,
                #[cfg(not(test))]
                store: (),
            },
        );
    }
    native_identity_matches(native_identity_fields(&identity(&state, handle)), native_identity_fields(captured)).then_some(state)
}

pub(super) fn retired() -> AdapterError {
    AdapterError::Unavailable("native runtime transport was retired or rebound".into())
}

#[cfg(test)]
#[path = "native_http_pool/mixed_capacity_tests.rs"]
mod mixed_capacity_tests;
