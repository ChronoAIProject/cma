//! Shared physical session admission gate and Ownership reserve floor
//! across live transports, detached settlement, and isolated probes.
use crate::agent_sandbox::native::RuntimeWorkloadScope;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex, Weak};

use super::{NativeHttpSlot, RuntimeWorkloadClass, TransportState};
use crate::hosted_native_session_admission_policy::{
    ephemeral_session_admission, ordinary_session_reserve, session_busy_counts, EphemeralAdmission,
    ReserveAdmission, SessionObservation,
};

pub(in crate::hosted::live::provider_transport) struct EphemeralWaitGuard(Arc<AtomicUsize>);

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
    // formal: blocked — Read the complete held gate roster in its original order. | BTreeMap and atomic slot observations | Supply every slot identifier and its lazy busy/exiting/ordinary observations to the checked count. | hosted::live::provider_transport::native_transport::tests::capacity_tests::gate_tests::concurrent_pools_racing_for_twelfth_ordinary_slot_preserve_four_session_ownership_reserve
    fn busy_counts(&self, exclude_id: Option<u64>) -> (usize, usize, usize) {
        let mut observations = Vec::with_capacity(self.slots.len());
        for (id, entry) in &self.slots {
            let busy = exclude_id != Some(*id) && entry.is_busy();
            let exiting = busy && entry.is_exiting();
            let ordinary = busy && !exiting && entry.is_ordinary_busy();
            observations.push(SessionObservation {
                id: *id,
                busy,
                exiting,
                ordinary,
            });
        }
        session_busy_counts(&observations, exclude_id)
    }

    // formal: blocked — Return the original ordinary reserve disposition. | BTreeMap roster and tracing | Use the checked count and reserve decision, preserving refusal-only telemetry. | hosted::live::provider_transport::native_transport::tests::capacity_tests::gate_tests::concurrent_pools_racing_for_twelfth_ordinary_slot_preserve_four_session_ownership_reserve
    fn check_ordinary_reserve(
        &self,
        exclude_id: Option<u64>,
        limit: usize,
    ) -> Option<OrdinaryReserveBlock> {
        let (total_busy, non_exiting_busy, non_exiting_ordinary) = self.busy_counts(exclude_id);
        match ordinary_session_reserve(total_busy, non_exiting_busy, non_exiting_ordinary, limit) {
            ReserveAdmission::Available => None,
            ReserveAdmission::WaitExiting => Some(OrdinaryReserveBlock::WaitExiting),
            ReserveAdmission::Refused => {
                tracing::debug!(
                    busy_others = non_exiting_busy,
                    limit,
                    "Native HTTP session reserve refused ordinary admission"
                );
                Some(OrdinaryReserveBlock::Refused)
            }
        }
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

/// Shared physical session admission authority across live transports,
/// detached receiver settlement, and isolated boot-proof probes.
pub(in crate::hosted::live::provider_transport) struct PhysicalSessionGate {
    pub(in crate::hosted::live::provider_transport) limit: usize,
    ordinary_limit: usize,
    inner: StdMutex<GateState>,
    wake: Arc<tokio::sync::Notify>,
    peak_allocated: AtomicUsize,
    peak_ordinary_in_use: AtomicUsize,
    waiting_ephemeral: Arc<AtomicUsize>,
    waiting_pooled_exiting: Arc<AtomicUsize>,
}

/// RAII token for one slot inside `PhysicalSessionGate`'s session ceiling.
/// For pooled slots, both `NativeHttpSlot` and the underlying Kubernetes
/// `RuntimeStream` teardown hold clones of `Arc<PhysicalSlot>` so map removal
/// or cancellation never releases the slot before stream teardown completes.
pub(in crate::hosted::live::provider_transport) struct PhysicalSlot {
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
    pub(in crate::hosted::live::provider_transport) fn new(
        config: crate::agent_sandbox::native::RuntimeCapacityConfig,
    ) -> Self {
        let limit = config.native_http_session_limit;
        Self {
            limit,
            ordinary_limit: limit
                - crate::agent_sandbox::native::RuntimeCapacityConfig::effective_session_reserve(
                    config.native_http_session_reserve,
                ),
            inner: Default::default(),
            wake: Default::default(),
            peak_allocated: Default::default(),
            peak_ordinary_in_use: Default::default(),
            waiting_ephemeral: Default::default(),
            waiting_pooled_exiting: Default::default(),
        }
    }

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

    pub(in crate::hosted::live::provider_transport) fn wake_handle(&self) -> Arc<tokio::sync::Notify> {
        self.wake.clone()
    }

    pub(in crate::hosted::live::provider_transport) fn notify_waiters(&self) {
        self.wake.notify_waiters();
    }

    pub(in crate::hosted::live::provider_transport) fn allocated_count(&self) -> usize {
        self.lock().slots.len()
    }

    pub(super) fn retry_state(&self) -> RetryState {
        let gate = self.lock();
        if gate.slots.len() < self.limit {
            RetryState::SlotAvailable
        } else if gate.has_exiting_slot() {
            RetryState::WaitExiting
        } else {
            RetryState::Exhausted
        }
    }

    pub(in crate::hosted::live::provider_transport) fn enter_ephemeral_wait(&self) -> EphemeralWaitGuard {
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

    pub(in crate::hosted::live::provider_transport) fn register_pool(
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
    ) -> PooledReuseAttempt {
        let ordinary = class.effective() == RuntimeWorkloadClass::Ordinary;
        let id = slot.physical_id();
        let mut gate = self.lock();
        if ordinary {
            match gate.check_ordinary_reserve(Some(id), self.ordinary_limit) {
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
        build: impl FnOnce(Arc<PhysicalSlot>, Arc<AtomicBool>, Arc<AtomicBool>) -> Arc<NativeHttpSlot>,
        install: impl FnOnce(&Arc<NativeHttpSlot>),
    ) -> PooledAllocation {
        let ordinary = class.effective() == RuntimeWorkloadClass::Ordinary;
        let id = {
            let mut gate = self.lock();
            if ordinary {
                match gate.check_ordinary_reserve(None, self.ordinary_limit) {
                    Some(OrdinaryReserveBlock::Refused) => return PooledAllocation::ReserveRefused,
                    Some(OrdinaryReserveBlock::WaitExiting) => {
                        return PooledAllocation::WaitExiting;
                    }
                    None => {}
                }
            }
            if gate.slots.len() >= self.limit {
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

    // formal: blocked — Observe and reserve the original ephemeral slot under the gate lock. | Mutex, BTreeMap and atomic occupancy | Apply the exact class and physical ceilings before allocating or requesting eviction. | hosted::live::provider_transport::native_transport::tests::capacity_tests::mixed_ordinary_opens_and_pooled_calls_enforce_four_session_ownership_reserve
    pub(super) fn try_acquire_ephemeral(
        self: &Arc<Self>,
        class: RuntimeWorkloadClass,
    ) -> EphemeralAttempt {
        let class = class.effective();
        let ordinary = class == RuntimeWorkloadClass::Ordinary;
        let limit = if ordinary {
            self.ordinary_limit
        } else {
            self.limit
        };
        let mut gate = self.lock();
        let (total_busy, _, _) = gate.busy_counts(None);
        match ephemeral_session_admission(total_busy, gate.slots.len(), limit, self.limit) {
            EphemeralAdmission::Wait => return EphemeralAttempt::Wait,
            EphemeralAdmission::NeedEvict => return EphemeralAttempt::NeedEvict,
            EphemeralAdmission::Acquire => {}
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
    pub(in crate::hosted::live::provider_transport) fn ephemeral_count(&self) -> usize {
        self.lock().ephemeral_count
    }
    pub(in crate::hosted::live::provider_transport) fn ordinary_in_use(&self) -> usize {
        self.lock().ordinary_in_use()
    }
    pub(in crate::hosted::live::provider_transport) fn peak_allocated(&self) -> usize {
        self.peak_allocated.load(Ordering::SeqCst)
    }
    pub(in crate::hosted::live::provider_transport) fn peak_ordinary_in_use(&self) -> usize {
        self.peak_ordinary_in_use.load(Ordering::SeqCst)
    }
    pub(in crate::hosted::live::provider_transport) fn waiting_ephemeral(&self) -> usize {
        self.waiting_ephemeral.load(Ordering::SeqCst)
    }
    pub(in crate::hosted::live::provider_transport) fn waiting_pooled_exiting(&self) -> usize {
        self.waiting_pooled_exiting.load(Ordering::SeqCst)
    }
    pub(in crate::hosted::live::provider_transport) fn closing_pooled_streams(&self) -> usize {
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
