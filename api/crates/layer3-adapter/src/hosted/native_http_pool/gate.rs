//! Shared physical 16-session admission gate and Ownership reserve floor
//! across live transports, detached settlement, and isolated probes.
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex, Weak};

use super::session::evict_idle_pooled;
use super::{NativeHttpSlot, RuntimeWorkloadClass, TransportState, MAX_HTTP_SESSIONS};

/// Minimum session headroom preserved for Continuity/Control (e.g. Ownership)
/// across every ordinary native HTTP admission (both pooled and ephemeral),
/// even when configured `native_http_session_reserve` is 0.
pub(in crate::hosted::provider_transport) const OWNERSHIP_SESSION_RESERVE_FLOOR: usize = 4;

pub(in crate::hosted::provider_transport) fn effective_session_reserve(
    configured_reserve: usize,
) -> usize {
    configured_reserve
        .max(OWNERSHIP_SESSION_RESERVE_FLOOR)
        .min(MAX_HTTP_SESSIONS.saturating_sub(1))
}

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

pub(in crate::hosted::provider_transport) struct EphemeralWaitGuard(Arc<AtomicUsize>);

impl Drop for EphemeralWaitGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

struct PooledOccupancy {
    slot: Weak<NativeHttpSlot>,
    in_pool: Arc<AtomicBool>,
    checked_out: Arc<AtomicBool>,
}

impl PooledOccupancy {
    fn is_busy(&self) -> bool {
        if !self.in_pool.load(Ordering::Acquire) {
            // Removed/evicted/cancelled from its pool map while a caller or
            // exiting connection driver still owns this physical slot.
            return true;
        }
        self.slot.strong_count() > 1 || self.checked_out.load(Ordering::Acquire)
    }

    fn is_exiting(&self) -> bool {
        !self.in_pool.load(Ordering::Acquire) && self.slot.strong_count() == 0
    }
}

enum SlotEntry {
    Reserved,
    Ephemeral,
    Pooled(PooledOccupancy),
}

impl SlotEntry {
    fn is_busy(&self) -> bool {
        match self {
            Self::Reserved | Self::Ephemeral => true,
            Self::Pooled(occupancy) => occupancy.is_busy(),
        }
    }

    fn is_exiting(&self) -> bool {
        matches!(self, Self::Pooled(occupancy) if occupancy.is_exiting())
    }
}

#[derive(Default)]
struct GateState {
    next_id: u64,
    ephemeral_count: usize,
    slots: BTreeMap<u64, SlotEntry>,
    pools: Vec<Weak<tokio::sync::Mutex<TransportState>>>,
}

impl GateState {
    fn busy_count(&self, exclude_id: Option<u64>) -> usize {
        self.slots
            .iter()
            .filter(|(id, entry)| exclude_id != Some(**id) && entry.is_busy())
            .count()
    }

    fn has_exiting_slot(&self) -> bool {
        self.slots.values().any(SlotEntry::is_exiting)
    }

    fn next_slot_id(&mut self) -> u64 {
        self.next_id = self.next_id.wrapping_add(1).max(1);
        while self.slots.contains_key(&self.next_id) {
            self.next_id = self.next_id.wrapping_add(1).max(1);
        }
        self.next_id
    }
}

/// Shared physical 16-session admission authority across live transports,
/// detached receiver settlement, and isolated boot-proof probes.
pub(in crate::hosted::provider_transport) struct PhysicalSessionGate {
    inner: StdMutex<GateState>,
    wake: Arc<tokio::sync::Notify>,
    peak_allocated: AtomicUsize,
    waiting_ephemeral: Arc<AtomicUsize>,
}

impl Default for PhysicalSessionGate {
    fn default() -> Self {
        Self {
            inner: StdMutex::new(GateState::default()),
            wake: Arc::new(tokio::sync::Notify::new()),
            peak_allocated: AtomicUsize::new(0),
            waiting_ephemeral: Arc::new(AtomicUsize::new(0)),
        }
    }
}

/// RAII token for one slot inside `PhysicalSessionGate`'s 16-session ceiling.
/// For pooled slots, both `NativeHttpSlot` and its spawned connection driver
/// hold clones of `Arc<PhysicalSlot>` so map removal or cancellation never
/// releases the slot before the connection driver drops its `RuntimeStream`.
pub(in crate::hosted::provider_transport) struct PhysicalSlot {
    id: u64,
    gate: Arc<PhysicalSessionGate>,
}

impl PhysicalSlot {
    pub(super) fn id(&self) -> u64 {
        self.id
    }

    pub(super) fn wake_handle(&self) -> Arc<tokio::sync::Notify> {
        self.gate.wake_handle()
    }
}

impl Drop for PhysicalSlot {
    fn drop(&mut self) {
        {
            let mut gate = self.gate.lock();
            if matches!(gate.slots.remove(&self.id), Some(SlotEntry::Ephemeral)) {
                gate.ephemeral_count = gate.ephemeral_count.saturating_sub(1);
            }
        }
        self.gate.wake.notify_waiters();
    }
}

pub(super) enum EphemeralAttempt {
    Acquired(PhysicalSlot),
    NeedEvict,
    Wait,
}

impl PhysicalSessionGate {
    fn lock(&self) -> std::sync::MutexGuard<'_, GateState> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(in crate::hosted::provider_transport) fn wake_handle(&self) -> Arc<tokio::sync::Notify> {
        self.wake.clone()
    }

    pub(in crate::hosted::provider_transport) fn notify_waiters(&self) {
        self.wake.notify_waiters();
    }

    pub(in crate::hosted::provider_transport) fn allocated_count(&self) -> usize {
        self.lock().slots.len()
    }

    pub(super) fn has_exiting_slot(&self) -> bool {
        self.lock().has_exiting_slot()
    }

    #[cfg(test)]
    pub(in crate::hosted::provider_transport) fn ephemeral_count(&self) -> usize {
        self.lock().ephemeral_count
    }

    #[cfg(test)]
    pub(in crate::hosted::provider_transport) fn peak_allocated(&self) -> usize {
        self.peak_allocated.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub(in crate::hosted::provider_transport) fn waiting_ephemeral(&self) -> usize {
        self.waiting_ephemeral.load(Ordering::SeqCst)
    }

    pub(in crate::hosted::provider_transport) fn enter_ephemeral_wait(&self) -> EphemeralWaitGuard {
        self.waiting_ephemeral.fetch_add(1, Ordering::SeqCst);
        EphemeralWaitGuard(self.waiting_ephemeral.clone())
    }

    pub(in crate::hosted::provider_transport) fn register_pool(
        &self,
        state: &Arc<tokio::sync::Mutex<TransportState>>,
    ) {
        let mut gate = self.lock();
        gate.pools.retain(|pool| pool.strong_count() > 0);
        let weak = Arc::downgrade(state);
        if !gate.pools.iter().any(|existing| existing.ptr_eq(&weak)) {
            gate.pools.push(weak);
        }
    }

    pub(super) fn admit_native_slot(
        &self,
        exclude_id: Option<u64>,
        class: RuntimeWorkloadClass,
        configured_reserve: usize,
    ) -> crate::Result<()> {
        let class = class.effective();
        if class != RuntimeWorkloadClass::Ordinary {
            return Ok(());
        }
        let reserve = effective_session_reserve(configured_reserve);
        let busy_others = self.lock().busy_count(exclude_id);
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

    pub(super) fn try_allocate_pooled(
        self: &Arc<Self>,
        build: impl FnOnce(Arc<PhysicalSlot>, Arc<AtomicBool>, Arc<AtomicBool>) -> Arc<NativeHttpSlot>,
    ) -> Option<Arc<NativeHttpSlot>> {
        let id = {
            let mut gate = self.lock();
            if gate.slots.len() >= MAX_HTTP_SESSIONS {
                return None;
            }
            let id = gate.next_slot_id();
            gate.slots.insert(id, SlotEntry::Reserved);
            let allocated = gate.slots.len();
            self.peak_allocated.fetch_max(allocated, Ordering::SeqCst);
            id
        };
        let physical = Arc::new(PhysicalSlot {
            id,
            gate: self.clone(),
        });
        let in_pool = Arc::new(AtomicBool::new(true));
        let checked_out = Arc::new(AtomicBool::new(false));
        let slot = build(physical, in_pool.clone(), checked_out.clone());
        self.lock().slots.insert(
            id,
            SlotEntry::Pooled(PooledOccupancy {
                slot: Arc::downgrade(&slot),
                in_pool,
                checked_out,
            }),
        );
        Some(slot)
    }

    pub(super) fn try_acquire_ephemeral(self: &Arc<Self>, limit: usize) -> EphemeralAttempt {
        let mut gate = self.lock();
        if gate.busy_count(None) >= limit {
            return EphemeralAttempt::Wait;
        }
        if gate.slots.len() >= MAX_HTTP_SESSIONS {
            return EphemeralAttempt::NeedEvict;
        }
        let id = gate.next_slot_id();
        gate.slots.insert(id, SlotEntry::Ephemeral);
        gate.ephemeral_count += 1;
        let allocated = gate.slots.len();
        self.peak_allocated.fetch_max(allocated, Ordering::SeqCst);
        EphemeralAttempt::Acquired(PhysicalSlot {
            id,
            gate: self.clone(),
        })
    }

    /// Evict one idle pooled slot from another pool sharing this gate (for
    /// example, detached receiver settlement reclaiming an idle live slot).
    /// Callers must hold NO `TransportState` mutex when invoking this method.
    pub(super) async fn evict_idle_from_other_pools(
        &self,
        current: &Arc<tokio::sync::Mutex<TransportState>>,
    ) -> bool {
        let others: Vec<Arc<tokio::sync::Mutex<TransportState>>> = {
            let mut gate = self.lock();
            gate.pools.retain(|pool| pool.strong_count() > 0);
            gate.pools
                .iter()
                .filter_map(Weak::upgrade)
                .filter(|pool| !Arc::ptr_eq(pool, current))
                .collect()
        };
        for pool in others {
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
}
