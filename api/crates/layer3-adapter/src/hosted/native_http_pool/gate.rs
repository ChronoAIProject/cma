//! Shared physical 16-session admission gate and Ownership reserve floor
//! across live transports, detached settlement, and isolated probes.
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex, Weak};

use super::{NativeHttpSlot, RuntimeWorkloadClass, TransportState, MAX_HTTP_SESSIONS};

/// Minimum session headroom preserved for Continuity/Control (e.g. Ownership)
/// across every ordinary native HTTP admission (both pooled and ephemeral),
/// even when configured `native_http_session_reserve` is 0.
#[cfg(test)]
pub(in crate::hosted::provider_transport) const OWNERSHIP_SESSION_RESERVE_FLOOR: usize =
    crate::agent_sandbox::RuntimeCapacityConfig::OWNERSHIP_SESSION_RESERVE_FLOOR;

pub(in crate::hosted::provider_transport) fn effective_session_reserve(
    configured_reserve: usize,
) -> usize {
    crate::agent_sandbox::RuntimeCapacityConfig::effective_session_reserve(configured_reserve)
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
    closing_streams: usize,
    ordinary: bool,
}

impl PooledOccupancy {
    fn is_busy(&self) -> bool {
        if !self.in_pool.load(Ordering::Acquire) {
            // Removed/evicted/cancelled from its pool map while a caller or
            // exiting connection teardown still owns this physical slot.
            return true;
        }
        self.slot.strong_count() > 1
            || self.checked_out.load(Ordering::Acquire)
            || self.closing_streams > 0
    }

    fn is_exiting(&self) -> bool {
        let in_pool = self.in_pool.load(Ordering::Acquire);
        (!in_pool && self.slot.strong_count() == 0)
            || (in_pool
                && self.slot.strong_count() <= 1
                && !self.checked_out.load(Ordering::Acquire)
                && self.closing_streams > 0)
    }

    fn is_ordinary_busy(&self) -> bool {
        self.ordinary && self.is_busy() && !self.is_exiting()
    }
}

enum SlotEntry {
    Reserved {
        ordinary: bool,
    },
    Ephemeral {
        ordinary: bool,
        exiting: Arc<AtomicBool>,
    },
    Pooled(PooledOccupancy),
}

impl SlotEntry {
    fn is_busy(&self) -> bool {
        match self {
            Self::Reserved { .. } | Self::Ephemeral { .. } => true,
            Self::Pooled(occupancy) => occupancy.is_busy(),
        }
    }

    fn is_exiting(&self) -> bool {
        match self {
            Self::Reserved { .. } => false,
            Self::Ephemeral { exiting, .. } => exiting.load(Ordering::Acquire),
            Self::Pooled(occupancy) => occupancy.is_exiting(),
        }
    }

    fn is_ordinary_busy(&self) -> bool {
        match self {
            Self::Reserved { ordinary } => *ordinary,
            Self::Ephemeral { ordinary, exiting } => *ordinary && !exiting.load(Ordering::Acquire),
            Self::Pooled(occupancy) => occupancy.is_ordinary_busy(),
        }
    }
}

#[derive(Default)]
struct GateState {
    next_id: u64,
    ephemeral_count: usize,
    slots: BTreeMap<u64, SlotEntry>,
    pools: Vec<Weak<tokio::sync::Mutex<TransportState>>>,
}

enum OrdinaryReserveBlock {
    Refused,
    WaitExiting,
}

impl GateState {
    fn busy_counts(&self, exclude_id: Option<u64>) -> (usize, usize, usize) {
        let mut total_busy = 0;
        let mut non_exiting_busy = 0;
        let mut non_exiting_ordinary = 0;
        for (id, entry) in &self.slots {
            if exclude_id == Some(*id) {
                continue;
            }
            if entry.is_busy() {
                total_busy += 1;
                if !entry.is_exiting() {
                    non_exiting_busy += 1;
                    if entry.is_ordinary_busy() {
                        non_exiting_ordinary += 1;
                    }
                }
            }
        }
        (total_busy, non_exiting_busy, non_exiting_ordinary)
    }

    fn check_ordinary_reserve(
        &self,
        exclude_id: Option<u64>,
        configured_reserve: usize,
    ) -> Option<OrdinaryReserveBlock> {
        let reserve = effective_session_reserve(configured_reserve);
        let limit = MAX_HTTP_SESSIONS - reserve;
        let (total_busy, non_exiting_busy, non_exiting_ordinary) = self.busy_counts(exclude_id);
        let has_exiting = total_busy > non_exiting_busy;
        if non_exiting_busy >= limit {
            if has_exiting && non_exiting_ordinary < limit {
                return Some(OrdinaryReserveBlock::WaitExiting);
            }
            tracing::debug!(
                busy_others = non_exiting_busy,
                reserve,
                "Native HTTP session reserve refused ordinary admission"
            );
            return Some(OrdinaryReserveBlock::Refused);
        }
        (total_busy >= limit).then_some(OrdinaryReserveBlock::WaitExiting)
    }

    fn ordinary_in_use(&self) -> usize {
        self.slots
            .values()
            .filter(|entry| entry.is_ordinary_busy())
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
#[derive(Default)]
pub(in crate::hosted::provider_transport) struct PhysicalSessionGate {
    inner: StdMutex<GateState>,
    wake: Arc<tokio::sync::Notify>,
    peak_allocated: AtomicUsize,
    peak_ordinary_in_use: AtomicUsize,
    waiting_ephemeral: Arc<AtomicUsize>,
    waiting_pooled_exiting: Arc<AtomicUsize>,
}

/// RAII token for one slot inside `PhysicalSessionGate`'s 16-session ceiling.
/// For pooled slots, both `NativeHttpSlot` and the underlying Kubernetes
/// `RuntimeStream` teardown hold clones of `Arc<PhysicalSlot>` so map removal
/// or cancellation never releases the slot before stream teardown completes.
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

    pub(super) fn gate_handle(&self) -> Arc<PhysicalSessionGate> {
        self.gate.clone()
    }
}

impl Drop for PhysicalSlot {
    fn drop(&mut self) {
        {
            let mut gate = self.gate.lock();
            if matches!(
                gate.slots.remove(&self.id),
                Some(SlotEntry::Ephemeral { .. })
            ) {
                gate.ephemeral_count = gate.ephemeral_count.saturating_sub(1);
            }
        }
        self.gate.wake.notify_waiters();
    }
}

pub(super) enum PooledReuseAttempt {
    Claimed(Arc<NativeHttpSlot>),
    ReserveRefused,
    WaitExiting,
}

pub(super) enum PooledAllocation {
    Allocated(Arc<NativeHttpSlot>),
    ReserveRefused,
    WaitExiting,
    NeedEvict,
}

pub(super) enum EphemeralAttempt {
    Acquired(PhysicalSlot, Arc<AtomicBool>),
    NeedEvict,
    Wait,
}

pub(super) enum RetryState {
    SlotAvailable,
    WaitExiting,
    Exhausted,
}

impl PhysicalSessionGate {
    fn lock(&self) -> std::sync::MutexGuard<'_, GateState> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn record_peaks(&self, gate: &GateState) {
        self.peak_allocated
            .fetch_max(gate.slots.len(), Ordering::SeqCst);
        self.peak_ordinary_in_use
            .fetch_max(gate.ordinary_in_use(), Ordering::SeqCst);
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

    pub(super) fn retry_state(&self) -> RetryState {
        let gate = self.lock();
        if gate.slots.len() < MAX_HTTP_SESSIONS {
            RetryState::SlotAvailable
        } else if gate.has_exiting_slot() {
            RetryState::WaitExiting
        } else {
            RetryState::Exhausted
        }
    }

    pub(in crate::hosted::provider_transport) fn enter_ephemeral_wait(&self) -> EphemeralWaitGuard {
        self.waiting_ephemeral.fetch_add(1, Ordering::SeqCst);
        EphemeralWaitGuard(self.waiting_ephemeral.clone())
    }

    pub(super) fn enter_pooled_exiting_wait(&self) -> EphemeralWaitGuard {
        self.waiting_pooled_exiting.fetch_add(1, Ordering::SeqCst);
        EphemeralWaitGuard(self.waiting_pooled_exiting.clone())
    }

    pub(super) fn add_pooled_closing(&self, id: u64) {
        if let Some(SlotEntry::Pooled(occupancy)) = self.lock().slots.get_mut(&id) {
            occupancy.closing_streams += 1;
        }
    }

    pub(super) fn finish_pooled_closing(&self, id: u64) {
        if let Some(SlotEntry::Pooled(occupancy)) = self.lock().slots.get_mut(&id) {
            occupancy.closing_streams = occupancy.closing_streams.saturating_sub(1);
        }
        self.wake.notify_waiters();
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

    /// Atomically verify the ordinary reserve ceiling and transition an
    /// existing pooled slot into caller-held busy occupancy under the gate lock.
    pub(super) fn try_admit_reused_pooled(
        &self,
        slot: &Arc<NativeHttpSlot>,
        class: RuntimeWorkloadClass,
        configured_reserve: usize,
    ) -> PooledReuseAttempt {
        let ordinary = class.effective() == RuntimeWorkloadClass::Ordinary;
        let id = slot.physical_id();
        let mut gate = self.lock();
        if ordinary {
            match gate.check_ordinary_reserve(Some(id), configured_reserve) {
                Some(OrdinaryReserveBlock::Refused) => return PooledReuseAttempt::ReserveRefused,
                Some(OrdinaryReserveBlock::WaitExiting) => return PooledReuseAttempt::WaitExiting,
                None => {}
            }
        }
        if let Some(SlotEntry::Pooled(occupancy)) = gate.slots.get_mut(&id) {
            if !occupancy.is_busy() || occupancy.is_exiting() || ordinary {
                occupancy.ordinary = ordinary;
            }
        }
        // Increment Arc strong_count inside the gate mutex so no concurrent
        // pool or ephemeral caller can observe this slot as idle after check.
        let claimed = slot.clone();
        self.record_peaks(&gate);
        PooledReuseAttempt::Claimed(claimed)
    }

    /// Atomically verify the ordinary reserve ceiling and reserve a physical
    /// slot under one gate lock before building and installing the pooled slot.
    pub(super) fn try_admit_and_allocate_pooled(
        self: &Arc<Self>,
        class: RuntimeWorkloadClass,
        configured_reserve: usize,
        build: impl FnOnce(Arc<PhysicalSlot>, Arc<AtomicBool>, Arc<AtomicBool>) -> Arc<NativeHttpSlot>,
        install: impl FnOnce(&Arc<NativeHttpSlot>),
    ) -> PooledAllocation {
        let ordinary = class.effective() == RuntimeWorkloadClass::Ordinary;
        let id = {
            let mut gate = self.lock();
            if ordinary {
                match gate.check_ordinary_reserve(None, configured_reserve) {
                    Some(OrdinaryReserveBlock::Refused) => return PooledAllocation::ReserveRefused,
                    Some(OrdinaryReserveBlock::WaitExiting) => {
                        return PooledAllocation::WaitExiting;
                    }
                    None => {}
                }
            }
            if gate.slots.len() >= MAX_HTTP_SESSIONS {
                return PooledAllocation::NeedEvict;
            }
            let id = gate.next_slot_id();
            gate.slots.insert(id, SlotEntry::Reserved { ordinary });
            self.record_peaks(&gate);
            id
        };
        let physical = Arc::new(PhysicalSlot {
            id,
            gate: self.clone(),
        });
        // Keep `in_pool = false` until `install` has added the map reference
        // (`strong_count == 2`) so occupancy never flickers idle between locks.
        let in_pool = Arc::new(AtomicBool::new(false));
        let checked_out = Arc::new(AtomicBool::new(false));
        let slot = build(physical, in_pool.clone(), checked_out.clone());
        install(&slot);
        {
            let mut gate = self.lock();
            in_pool.store(true, Ordering::Release);
            gate.slots.insert(
                id,
                SlotEntry::Pooled(PooledOccupancy {
                    slot: Arc::downgrade(&slot),
                    in_pool,
                    checked_out,
                    closing_streams: 0,
                    ordinary,
                }),
            );
            self.record_peaks(&gate);
        }
        PooledAllocation::Allocated(slot)
    }

    pub(super) fn try_acquire_ephemeral(
        self: &Arc<Self>,
        class: RuntimeWorkloadClass,
        configured_reserve: usize,
    ) -> EphemeralAttempt {
        let class = class.effective();
        let ordinary = class == RuntimeWorkloadClass::Ordinary;
        let limit = if ordinary {
            MAX_HTTP_SESSIONS - effective_session_reserve(configured_reserve)
        } else {
            MAX_HTTP_SESSIONS
        };
        let mut gate = self.lock();
        let (total_busy, _, _) = gate.busy_counts(None);
        if total_busy >= limit {
            return EphemeralAttempt::Wait;
        }
        if gate.slots.len() >= MAX_HTTP_SESSIONS {
            return EphemeralAttempt::NeedEvict;
        }
        let id = gate.next_slot_id();
        let exiting = Arc::new(AtomicBool::new(false));
        gate.slots.insert(
            id,
            SlotEntry::Ephemeral {
                ordinary,
                exiting: exiting.clone(),
            },
        );
        gate.ephemeral_count += 1;
        self.record_peaks(&gate);
        EphemeralAttempt::Acquired(
            PhysicalSlot {
                id,
                gate: self.clone(),
            },
            exiting,
        )
    }

    pub(super) fn other_pools(
        &self,
        current: &Arc<tokio::sync::Mutex<TransportState>>,
    ) -> Vec<Arc<tokio::sync::Mutex<TransportState>>> {
        let mut gate = self.lock();
        gate.pools.retain(|pool| pool.strong_count() > 0);
        gate.pools
            .iter()
            .filter_map(Weak::upgrade)
            .filter(|pool| !Arc::ptr_eq(pool, current))
            .collect()
    }
}

#[cfg(test)]
impl PhysicalSessionGate {
    pub(in crate::hosted::provider_transport) fn ephemeral_count(&self) -> usize {
        self.lock().ephemeral_count
    }
    pub(in crate::hosted::provider_transport) fn ordinary_in_use(&self) -> usize {
        self.lock().ordinary_in_use()
    }
    pub(in crate::hosted::provider_transport) fn peak_allocated(&self) -> usize {
        self.peak_allocated.load(Ordering::SeqCst)
    }
    pub(in crate::hosted::provider_transport) fn peak_ordinary_in_use(&self) -> usize {
        self.peak_ordinary_in_use.load(Ordering::SeqCst)
    }
    pub(in crate::hosted::provider_transport) fn waiting_ephemeral(&self) -> usize {
        self.waiting_ephemeral.load(Ordering::SeqCst)
    }
    pub(in crate::hosted::provider_transport) fn waiting_pooled_exiting(&self) -> usize {
        self.waiting_pooled_exiting.load(Ordering::SeqCst)
    }
    pub(in crate::hosted::provider_transport) fn closing_pooled_streams(&self) -> usize {
        self.lock()
            .slots
            .values()
            .map(|entry| match entry {
                SlotEntry::Pooled(occupancy) => occupancy.closing_streams,
                _ => 0,
            })
            .sum()
    }
}
