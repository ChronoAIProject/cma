//! Unified 16-session pooled and ephemeral admission built on `PhysicalSessionGate`.
use std::sync::Arc;

pub(super) use super::gate::CheckedOutGuard;
use super::gate::EphemeralAttempt;
pub(in crate::hosted::provider_transport) use super::gate::{
    effective_session_reserve, NotifyOnDrop, PhysicalSessionGate, PhysicalSlot,
    OWNERSHIP_SESSION_RESERVE_FLOOR,
};
use super::telemetry::{Gauge, Refusal};
use super::{
    busy_slot, cancel_incarnation, identity, retired, state_matches_endpoint, AdapterError,
    NativeHttpLane, NativeHttpSlot, ProviderHostedControlTransport, RuntimeDiscovery,
    RuntimeEndpoint, RuntimeWorkloadClass, TransportState, MAX_HTTP_SESSIONS,
};

/// RAII occupancy for one live unpooled ephemeral native HTTP stream inside
/// the unified `MAX_HTTP_SESSIONS` (16) ceiling.
/// Field drop order releases telemetry (`Busy` before `Slots`), then drops the
/// `PhysicalSlot` (decrementing occupancy and waking waiters last).
pub(in crate::hosted::provider_transport) struct EphemeralSessionGuard {
    _busy: super::telemetry::Guard,
    _slot: super::telemetry::Guard,
    _physical: PhysicalSlot,
}

/// Evict the least recently used idle pooled slot, preferring non-Ownership
/// lanes before Ownership lanes so Ownership stays warm under burst traffic.
pub(super) fn evict_idle_pooled(state: &mut TransportState) -> Option<Arc<NativeHttpSlot>> {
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
        let configured_reserve = self.runtime_capacity.config().native_http_session_reserve;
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
            let replaces_incarnation = state.native_http.iter().any(|((runtime, _), slot)| {
                runtime == handle && (slot.identity != *expected || slot.binding != *binding)
            });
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
                let compatible = state
                    .native_http
                    .iter()
                    .filter(|((runtime, _), _)| runtime == handle)
                    .all(|(_, slot)| {
                        (slot.identity == *expected && slot.binding == current)
                            || captured.iter().any(|old| {
                                slot.identity == old.identity && slot.binding == old.binding
                            })
                    });
                if identity(&state, handle) != *expected || !compatible {
                    // A late proof cannot remove a different incarnation installed
                    // during discovery. A new sibling of a captured old incarnation
                    // is still fenced below, even if its Arc was not yet captured.
                    return Err(retired());
                }
                for slot in &captured {
                    if slot.identity != *expected || slot.binding != current {
                        cancel_incarnation(&mut state, &self.native_sessions, handle, slot);
                    }
                }
                if current != *binding {
                    return Err(AdapterError::Rejected(
                        "Sandbox Pod changed before HTTP lane replacement".into(),
                    ));
                }
            }
            let reuse_id = state
                .native_http
                .get(&key)
                .filter(|slot| slot.identity == *expected && slot.binding == *binding)
                .map(|slot| slot.physical_id());
            self.native_sessions
                .admit_native_slot(reuse_id, class, configured_reserve)
                .inspect_err(|_| telemetry.refused(lane, class, Refusal::Reserve))?;
            if let Some(slot) = reuse_id.and_then(|_| state.native_http.get(&key)) {
                return Ok(slot.clone());
            }
            if let Some(slot) = state.native_http.remove(&key) {
                slot.mark_removed();
                slot.cancel();
            }
            if let Some(slot) =
                self.native_sessions
                    .try_allocate_pooled(|physical, in_pool, checked_out| {
                        NativeHttpSlot::new(
                            lane,
                            expected.clone(),
                            binding.clone(),
                            telemetry.clone(),
                            (physical, in_pool, checked_out),
                        )
                    })
            {
                state.native_http.insert(key, slot.clone());
                return Ok(slot);
            }
            let evicted = evict_idle_pooled(&mut state);
            drop(state);
            let reclaimed = if let Some(slot) = evicted {
                drop(slot);
                true
            } else {
                self.native_sessions
                    .evict_idle_from_other_pools(&self.state)
                    .await
            };
            if reclaimed {
                if self.native_sessions.allocated_count() >= MAX_HTTP_SESSIONS {
                    notified.await;
                }
                continue;
            }
            if self.native_sessions.has_exiting_slot() {
                notified.await;
                continue;
            }
            telemetry.refused(lane, class, Refusal::Exhausted);
            return Err(
                crate::agent_sandbox::RuntimeCapacityFailure::native_http_sessions(class).into(),
            );
        }
    }

    /// Wait for and claim one slot in the unified 16-session ceiling for an
    /// unpooled ephemeral stream, preserving Ownership/Continuity headroom and
    /// evicting idle pooled slots only as needed to stay strictly `<= 16`.
    pub(in crate::hosted::provider_transport) async fn acquire_ephemeral_session(
        &self,
        endpoint: &RuntimeEndpoint,
        class: RuntimeWorkloadClass,
    ) -> crate::Result<EphemeralSessionGuard> {
        let class = class.effective();
        let reserve =
            effective_session_reserve(self.runtime_capacity.config().native_http_session_reserve);
        let limit = if class == RuntimeWorkloadClass::Ordinary {
            MAX_HTTP_SESSIONS - reserve
        } else {
            MAX_HTTP_SESSIONS
        };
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
                match self.native_sessions.try_acquire_ephemeral(limit) {
                    EphemeralAttempt::Acquired(physical) => {
                        let telemetry = self.pool_telemetry(&mut state);
                        let slot_guard = telemetry.guard(Gauge::Slots);
                        let busy_guard = telemetry.guard(Gauge::Busy);
                        return Ok(EphemeralSessionGuard {
                            _busy: busy_guard,
                            _slot: slot_guard,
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
                            self.native_sessions
                                .evict_idle_from_other_pools(&self.state)
                                .await
                        };
                        if evicted_any && self.native_sessions.allocated_count() < MAX_HTTP_SESSIONS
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
}
