//! Unified pooled and ephemeral admission built on `PhysicalSessionGate`.
use super::renewal_pod;
use crate::agent_sandbox::RuntimeWorkloadScope;
use cma_sandbox_adapter::capacity_model::native_http_sessions;
use cma_sandbox_adapter::hosted_native_session_admission_policy::{
    native_session_compatible, native_session_replaces, pooled_finish_teardown,
    pooled_mark_closing, ClosingState,
};
use cma_sandbox_adapter::receiver_renewal::matches_renewal_pod;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Minimum session headroom preserved for Continuity/Control (e.g. Ownership)
/// across every ordinary native HTTP admission (both pooled and ephemeral),
/// even when configured `native_http_session_reserve` is 0.
#[cfg(test)]
pub(in crate::hosted::provider_transport) const OWNERSHIP_SESSION_RESERVE_FLOOR: usize =
    crate::agent_sandbox::RuntimeCapacityConfig::OWNERSHIP_SESSION_RESERVE_FLOOR;

#[cfg(test)]
pub(in crate::hosted::provider_transport) fn effective_session_reserve(
    configured_reserve: usize,
) -> usize {
    crate::agent_sandbox::RuntimeCapacityConfig::effective_session_reserve(configured_reserve)
}

use super::gate::{EphemeralAttempt, PooledAllocation, PooledReuseAttempt, RetryState};
pub(in crate::hosted::provider_transport) use super::gate::{PhysicalSessionGate, PhysicalSlot};
use super::telemetry::{Gauge, Refusal};
use super::{
    busy_slot, cancel_incarnation, identity, retired, state_matches_endpoint, AdapterError,
    NativeHttpLane, NativeHttpSlot, ProviderHostedControlTransport, RuntimeDiscovery,
    RuntimeEndpoint, RuntimeWorkloadClass, TransportState,
};

pub(in crate::hosted::provider_transport) struct NotifyOnDrop(
    pub(in crate::hosted::provider_transport) Arc<tokio::sync::Notify>,
);

impl Drop for NotifyOnDrop {
    fn drop(&mut self) {
        self.0.notify_waiters();
    }
}

pub(super) struct CheckedOutGuard(Arc<AtomicBool>);

impl CheckedOutGuard {
    pub(super) fn acquire(flag: Arc<AtomicBool>) -> Self {
        flag.store(true, Ordering::Release);
        Self(flag)
    }
}

impl Drop for CheckedOutGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

pub(in crate::hosted::provider_transport) struct MarkExitingOnDrop(
    pub(in crate::hosted::provider_transport) Arc<AtomicBool>,
);

impl Drop for MarkExitingOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

struct PooledStreamLifecycle {
    slot_id: u64,
    gate: Arc<PhysicalSessionGate>,
    state: std::sync::Mutex<ClosingState>,
}

impl PooledStreamLifecycle {
    // formal: blocked — Charge a closing stream only on its original Active transition. | Mutex and session gate | Apply the checked transition while holding the lifecycle state before charging the gate. | hosted::provider_transport::native_transport::tests::capacity_tests::gate_tests::closing_ordinary_pooled_connection_stays_charged_until_teardown_joins_preserving_ownership_reserve
    fn mark_closing(&self) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(next) = pooled_mark_closing(*state) {
            *state = next;
            self.gate.add_pooled_closing(self.slot_id);
        }
    }

    // formal: blocked — Finish the original stream and release only an existing closing charge. | Mutex and session gate | Apply the checked transition before releasing the gate charge. | hosted::provider_transport::native_transport::tests::capacity_tests::gate_tests::closing_ordinary_pooled_connection_stays_charged_until_teardown_joins_preserving_ownership_reserve
    fn finish_teardown(&self) {
        let was_closing = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let (next, was_closing) = pooled_finish_teardown(*state);
            *state = next;
            was_closing
        };
        if was_closing {
            self.gate.finish_pooled_closing(self.slot_id);
        }
    }
}

/// Marks a pooled `RuntimeStream` as closing on drop so the slot stays charged
/// against the ordinary limit before checkout or slot handles release.
pub(in crate::hosted::provider_transport) struct MarkPooledClosingOnDrop(
    Arc<PooledStreamLifecycle>,
);

impl MarkPooledClosingOnDrop {
    pub(in crate::hosted::provider_transport) fn clone_marker(&self) -> Self {
        Self(self.0.clone())
    }
}

impl Drop for MarkPooledClosingOnDrop {
    fn drop(&mut self) {
        self.0.mark_closing();
    }
}

/// Attached to `RuntimeStream` teardown so a closing pooled connection stays
/// charged until the Kubernetes driver task joins, then wakes gate waiters.
pub(in crate::hosted::provider_transport) struct PooledStreamTeardownGuard(
    Arc<PooledStreamLifecycle>,
);

impl Drop for PooledStreamTeardownGuard {
    fn drop(&mut self) {
        self.0.finish_teardown();
    }
}

pub(super) fn begin_pooled_stream_lifecycle(
    physical: &PhysicalSlot,
) -> (MarkPooledClosingOnDrop, PooledStreamTeardownGuard) {
    let lifecycle = Arc::new(PooledStreamLifecycle {
        slot_id: physical.id(),
        gate: physical.gate_handle(),
        state: std::sync::Mutex::new(ClosingState::Active),
    });
    (
        MarkPooledClosingOnDrop(lifecycle.clone()),
        PooledStreamTeardownGuard(lifecycle),
    )
}

/// Evict one idle pooled slot from another pool sharing this gate (for
/// example, detached receiver settlement reclaiming an idle live slot).
/// Callers must hold NO `TransportState` mutex when invoking this method.
async fn evict_idle_from_other_pools(
    gate: &PhysicalSessionGate,
    current: &Arc<tokio::sync::Mutex<TransportState>>,
) -> bool {
    for pool in gate.other_pools(current) {
        let evicted = {
            let mut state = pool.lock().await;
            evict_idle_pooled(&mut state)
        };
        if let Some(slot) = evicted {
            drop(slot);
            return true;
        }
    }
    false
}

/// RAII occupancy for one live unpooled ephemeral native HTTP stream inside
/// the shared physical session ceiling.
/// Field drop order releases telemetry (`Busy` before `Slots`), then drops the
/// `PhysicalSlot` (decrementing occupancy and waking waiters last).
pub(in crate::hosted::provider_transport) struct EphemeralSessionGuard {
    _busy: super::telemetry::Guard,
    _slot: super::telemetry::Guard,
    exiting: Arc<AtomicBool>,
    _physical: PhysicalSlot,
}

impl EphemeralSessionGuard {
    pub(in crate::hosted::provider_transport) fn exiting_handle(&self) -> Arc<AtomicBool> {
        self.exiting.clone()
    }
}

/// Evict the least recently used idle pooled slot, preferring non-Ownership
/// lanes before Ownership lanes so Ownership stays warm under burst traffic.
fn evict_idle_pooled(state: &mut TransportState) -> Option<Arc<NativeHttpSlot>> {
    let idle = state
        .native_http
        .iter()
        .filter(|(_, slot)| !busy_slot(slot))
        .min_by_key(|((_, lane), slot)| {
            (
                *lane == NativeHttpLane::Ownership,
                *slot.last_used.lock().unwrap(),
            )
        })
        .map(|(key, _)| key.clone())?;
    let slot = state.native_http.remove(&idle)?;
    slot.mark_removed();
    slot.cancel();
    Some(slot)
}

impl ProviderHostedControlTransport {
    // formal: blocked — Read and recheck the observed provider incarnation before replacing a pooled lane. | Tokio lock, Kube Pod read and Arc custody | Check the complete observed and captured slot lists, retain the original recheck and cancel only their mismatching incarnation. | hosted::provider_transport::native_transport::tests::ownership_contention_tests::late_old_incarnation_invalidation_preserves_new_pod_slots
    pub(in crate::hosted::provider_transport) async fn native_slot_for_class(
        &self,
        endpoint: &RuntimeEndpoint,
        lane: NativeHttpLane,
        class: RuntimeWorkloadClass,
    ) -> crate::Result<Arc<NativeHttpSlot>> {
        let (handle, binding) = endpoint.native_binding().ok_or_else(retired)?;
        let expected = endpoint.native_identity().ok_or_else(retired)?;
        let key = (handle.clone(), lane);
        let class = class.effective();
        self.native_sessions.register_pool(&self.state);
        let wake = self.native_sessions.wake_handle();
        loop {
            let notified = wake.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let mut state = self.state.lock().await;
            let telemetry = self.pool_telemetry(&mut state);
            if identity(&state, handle) != *expected {
                return Err(retired());
            }
            let replaces_incarnation = {
                let rows: Vec<_> = state
                    .native_http
                    .iter()
                    .map(|((runtime, _), slot)| renewal_pod(runtime, &slot.identity, &slot.binding))
                    .collect();
                native_session_replaces(&rows, renewal_pod(handle, expected, binding))
            };
            if replaces_incarnation {
                let captured: Vec<_> = state
                    .native_http
                    .iter()
                    .filter(|((runtime, _), _)| runtime == handle)
                    .map(|(_, slot)| slot.clone())
                    .collect();
                // A concurrently discovered endpoint can bypass reused-send
                // mismatch handling. Prove its incarnation before replacing either
                // lane, including when only its sibling is currently cached.
                drop(state);
                let RuntimeDiscovery::AgentSandbox(client) = &self.client else {
                    return Err(retired());
                };
                let current = client.pod_binding(handle).await?;
                state = self.state.lock().await;
                let compatible = {
                    let rows: Vec<_> = state
                        .native_http
                        .iter()
                        .map(|((runtime, _), slot)| {
                            renewal_pod(runtime, &slot.identity, &slot.binding)
                        })
                        .collect();
                    let captured_rows: Vec<_> = captured
                        .iter()
                        .map(|slot| renewal_pod(handle, &slot.identity, &slot.binding))
                        .collect();
                    native_session_compatible(
                        &rows,
                        &captured_rows,
                        renewal_pod(handle, expected, &current),
                    )
                };
                if identity(&state, handle) != *expected || !compatible {
                    // A late proof cannot remove a different incarnation installed
                    // during discovery. A new sibling of a captured old incarnation
                    // is still fenced below, even if its Arc was not yet captured.
                    return Err(retired());
                }
                for slot in &captured {
                    if !matches_renewal_pod(
                        renewal_pod(handle, &slot.identity, &slot.binding),
                        renewal_pod(handle, expected, &current),
                    ) {
                        cancel_incarnation(&mut state, &self.native_sessions, handle, slot);
                    }
                }
                if !matches_renewal_pod(
                    renewal_pod(handle, expected, &current),
                    renewal_pod(handle, expected, binding),
                ) {
                    return Err(AdapterError::Rejected(
                        "Sandbox Pod changed before HTTP lane replacement".into(),
                    ));
                }
            }
            let mut stolen_key = None;
            let renewal_active = state.has_ownership_renewal(handle);
            let reuse_attempt = match state
                .native_http
                .get(&key)
                .filter(|slot| slot.identity == *expected && slot.binding == *binding)
            {
                Some(existing) => Some(
                    self.native_sessions
                        .try_admit_reused_pooled(existing, class),
                ),
                None => state.native_http.iter().find_map(|(other_key, sibling)| {
                    let (runtime, other) = other_key;
                    (runtime == handle
                        && lane.can_borrow_idle_connection_from(*other, renewal_active)
                        && sibling.identity == *expected
                        && sibling.binding == *binding
                        && sibling.reusable_for(lane)
                        && !busy_slot(sibling)
                        && sibling.has_idle_live_connection())
                    .then(|| {
                        stolen_key = Some(other_key.clone());
                        self.native_sessions.try_admit_reused_pooled(sibling, class)
                    })
                }),
            };
            if let Some(attempt) = reuse_attempt {
                match attempt {
                    PooledReuseAttempt::Claimed(slot) => {
                        if let Some(old_key) = stolen_key {
                            slot.cancel_idle_timer();
                            state.native_http.remove(&old_key);
                            slot.set_lane(lane);
                            if let Some(stale) = state.native_http.insert(key, slot.clone()) {
                                stale.mark_removed();
                                stale.cancel();
                            }
                        }
                        return Ok(slot);
                    }
                    PooledReuseAttempt::ReserveRefused => {
                        telemetry.refused(lane, class, Refusal::Reserve);
                        return Err(native_http_sessions(class).into());
                    }
                    PooledReuseAttempt::WaitExiting => {
                        drop(state);
                        let _waiting = self.native_sessions.enter_pooled_exiting_wait();
                        notified.await;
                        continue;
                    }
                }
            }
            if let Some(slot) = state.native_http.remove(&key) {
                slot.mark_removed();
                slot.cancel();
            }
            let allocation = self.native_sessions.try_admit_and_allocate_pooled(
                class,
                |physical, in_pool, checked_out| {
                    NativeHttpSlot::new(
                        lane,
                        expected.clone(),
                        binding.clone(),
                        telemetry.clone(),
                        (physical, in_pool, checked_out),
                    )
                },
                |slot| {
                    state.native_http.insert(key.clone(), slot.clone());
                },
            );
            match allocation {
                PooledAllocation::Allocated(slot) => return Ok(slot),
                PooledAllocation::ReserveRefused => {
                    telemetry.refused(lane, class, Refusal::Reserve);
                    return Err(native_http_sessions(class).into());
                }
                PooledAllocation::WaitExiting => {
                    drop(state);
                    let _waiting = self.native_sessions.enter_pooled_exiting_wait();
                    notified.await;
                    continue;
                }
                PooledAllocation::NeedEvict => {}
            }
            let evicted = evict_idle_pooled(&mut state);
            drop(state);
            let reclaimed = if let Some(slot) = evicted {
                drop(slot);
                true
            } else {
                evict_idle_from_other_pools(&self.native_sessions, &self.state).await
            };
            if reclaimed {
                if self.native_sessions.allocated_count() >= self.native_sessions.limit {
                    notified.await;
                }
                continue;
            }
            match self.native_sessions.retry_state() {
                RetryState::SlotAvailable => continue,
                RetryState::WaitExiting => {
                    notified.await;
                    continue;
                }
                RetryState::Exhausted => {
                    telemetry.refused(lane, class, Refusal::Exhausted);
                    return Err(native_http_sessions(class).into());
                }
            }
        }
    }

    /// Wait for and claim one slot in the shared physical pool for an
    /// unpooled ephemeral stream, preserving Ownership/Continuity headroom and
    /// evicting idle pooled slots only as needed to stay within the configured ceiling.
    pub(in crate::hosted::provider_transport) async fn acquire_ephemeral_session(
        &self,
        endpoint: &RuntimeEndpoint,
        class: RuntimeWorkloadClass,
    ) -> crate::Result<EphemeralSessionGuard> {
        let class = class.effective();
        self.native_sessions.register_pool(&self.state);
        let wake = self.native_sessions.wake_handle();
        loop {
            // Register before locking state so a synchronous release cannot be missed.
            let notified = wake.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let mut state = self.state.lock().await;
                if !state_matches_endpoint(&state, endpoint) {
                    return Err(retired());
                }
                match self.native_sessions.try_acquire_ephemeral(class) {
                    EphemeralAttempt::Acquired(physical, exiting) => {
                        let telemetry = self.pool_telemetry(&mut state);
                        let slot_guard = telemetry.guard(Gauge::Slots);
                        let busy_guard = telemetry.guard(Gauge::Busy);
                        return Ok(EphemeralSessionGuard {
                            _busy: busy_guard,
                            _slot: slot_guard,
                            exiting,
                            _physical: physical,
                        });
                    }
                    EphemeralAttempt::NeedEvict => {
                        let evicted = evict_idle_pooled(&mut state);
                        drop(state);
                        let evicted_any = if let Some(slot) = evicted {
                            drop(slot);
                            true
                        } else {
                            evict_idle_from_other_pools(&self.native_sessions, &self.state).await
                        };
                        if evicted_any
                            && self.native_sessions.allocated_count() < self.native_sessions.limit
                        {
                            continue;
                        }
                    }
                    EphemeralAttempt::Wait => {}
                }
            }
            let _waiting = self.native_sessions.enter_ephemeral_wait();
            notified.await;
        }
    }

    /// Evict idle cached `native_http` slots for `handle`, closing their pooled
    /// Kubernetes exec/port-forward streams without touching bindings, active
    /// attachments, or remote runtime state.
    pub(in crate::hosted::provider_transport) async fn release_idle_native_http(
        &self,
        handle: &crate::RuntimeHandle,
    ) {
        let evicted: Vec<Arc<NativeHttpSlot>> = {
            let mut state = self.state.lock().await;
            let keys: Vec<_> = state
                .native_http
                .iter()
                .filter(|((runtime, _), slot)| runtime == handle && !busy_slot(slot))
                .map(|(key, _)| key.clone())
                .collect();
            keys.into_iter()
                .filter_map(|key| {
                    let slot = state.native_http.remove(&key)?;
                    slot.mark_removed();
                    slot.cancel();
                    Some(slot)
                })
                .collect()
        };
        if !evicted.is_empty() {
            drop(evicted);
            self.native_sessions.notify_waiters();
        }
    }
}
