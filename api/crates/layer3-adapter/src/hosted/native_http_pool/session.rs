//! Unified 16-session ceiling accounting shared by pooled and ephemeral native HTTP streams.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use super::telemetry::{self, Gauge};
use super::{busy_slot, retired, state_matches_endpoint, NativeHttpLane, MAX_HTTP_SESSIONS};
use super::{
    ProviderHostedControlTransport, RuntimeEndpoint, RuntimeHandle, RuntimeWorkloadClass,
    TransportState,
};

/// Minimum session headroom preserved for Continuity/Control (e.g. Ownership)
/// under unpooled ephemeral bursts, even when `native_http_session_reserve` is 0.
pub(super) const EPHEMERAL_SESSION_RESERVE_FLOOR: usize = 4;

pub(in crate::hosted::provider_transport) struct NotifyOnDrop(
    pub(in crate::hosted::provider_transport) Arc<tokio::sync::Notify>,
);

impl Drop for NotifyOnDrop {
    fn drop(&mut self) {
        self.0.notify_waiters();
    }
}

struct EphemeralCountGuard(Arc<AtomicUsize>);

impl Drop for EphemeralCountGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// RAII occupancy for one live unpooled ephemeral native HTTP stream inside
/// the unified `MAX_HTTP_SESSIONS` (16) ceiling.
/// Field drop order releases telemetry (`Busy` before `Slots`), decrements the
/// shared ephemeral counter, and wakes waiting callers last.
pub(in crate::hosted::provider_transport) struct EphemeralSessionGuard {
    _busy: telemetry::Guard,
    _slot: telemetry::Guard,
    _count: EphemeralCountGuard,
    _wake: NotifyOnDrop,
}

pub(super) fn admit_native_slot(
    state: &TransportState,
    key: &(RuntimeHandle, NativeHttpLane),
    class: RuntimeWorkloadClass,
    reserve: usize,
) -> crate::Result<()> {
    if reserve == 0 || class != RuntimeWorkloadClass::Ordinary {
        return Ok(());
    }
    // Slot handles cover queued requests and checked-out leases. Their existing
    // RAII lifetime releases admission on cancellation/unwind; idle cache entries
    // need no permit. Reusing a lane cannot add another occupied session, but it
    // still needs this check so an idle privileged slot cannot bypass the reserve.
    let busy_others = state
        .native_http
        .iter()
        .filter(|(other, slot)| *other != key && busy_slot(slot))
        .count()
        + state.ephemeral_sessions();
    if busy_others >= MAX_HTTP_SESSIONS - reserve {
        tracing::debug!(
            busy_others,
            reserve,
            "Native HTTP session reserve refused ordinary admission"
        );
        return Err(
            crate::agent_sandbox::RuntimeCapacityFailure::native_http_sessions(class).into(),
        );
    }
    Ok(())
}

pub(super) fn ephemeral_session_reserve(configured_reserve: usize) -> usize {
    configured_reserve
        .max(EPHEMERAL_SESSION_RESERVE_FLOOR)
        .min(MAX_HTTP_SESSIONS.saturating_sub(1))
}

/// Evict the least recently used idle pooled slot, preferring non-Ownership
/// lanes before Ownership lanes so Ownership stays warm under burst traffic.
pub(super) fn evict_idle_pooled(state: &mut TransportState) -> bool {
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
        .map(|(key, _)| key.clone());
    if let Some(idle) = idle {
        state.native_http.remove(&idle);
        true
    } else {
        false
    }
}

impl ProviderHostedControlTransport {
    /// Wait for and claim one slot in the unified 16-session ceiling for an
    /// unpooled ephemeral stream, preserving Ownership/Continuity headroom and
    /// evicting idle pooled slots only as needed to stay strictly `<= 16`.
    pub(in crate::hosted::provider_transport) async fn acquire_ephemeral_session(
        &self,
        endpoint: &RuntimeEndpoint,
        class: RuntimeWorkloadClass,
    ) -> crate::Result<EphemeralSessionGuard> {
        let class = class.effective();
        let configured_reserve = self.runtime_capacity.config().native_http_session_reserve;
        let wake = self.state.lock().await.native_session_wake.clone();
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
                let busy_pooled = state
                    .native_http
                    .values()
                    .filter(|slot| busy_slot(slot))
                    .count();
                let ephemeral = state.ephemeral_sessions();
                let busy_total = busy_pooled + ephemeral;
                let limit = if class == RuntimeWorkloadClass::Ordinary {
                    MAX_HTTP_SESSIONS - ephemeral_session_reserve(configured_reserve)
                } else {
                    MAX_HTTP_SESSIONS
                };
                if busy_total < limit {
                    let mut room = true;
                    while state.native_http.len() + state.ephemeral_sessions() >= MAX_HTTP_SESSIONS
                    {
                        if !evict_idle_pooled(&mut state) {
                            room = false;
                            break;
                        }
                    }
                    if room {
                        let telemetry = self.pool_telemetry(&mut state);
                        let slot_guard = telemetry.guard(Gauge::Slots);
                        let busy_guard = telemetry.guard(Gauge::Busy);
                        state
                            .native_ephemeral_sessions
                            .fetch_add(1, Ordering::SeqCst);
                        let count = state.native_ephemeral_sessions.clone();
                        let wake = state.native_session_wake.clone();
                        return Ok(EphemeralSessionGuard {
                            _busy: busy_guard,
                            _slot: slot_guard,
                            _count: EphemeralCountGuard(count),
                            _wake: NotifyOnDrop(wake),
                        });
                    }
                }
            }
            notified.await;
        }
    }
}
