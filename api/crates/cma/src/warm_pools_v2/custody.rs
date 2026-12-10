//! The durable authority a leased reconcile must still hold at its first
//! provider mutation.
//!
//! The provider fences a write to a pool it can read, but nothing fences the
//! creation of a pool that is absent: a retirement that removed the objects
//! leaves none to carry its greater fence. So an attempt reads its own target
//! after any hold and refuses early, writing nothing, unless that record still
//! names its lease with time to spare and retirement has not begun. The read
//! only refuses early: the permit admission that follows is the write ordered
//! with retirement (`reconciler::dispatch`).
use layer2_core::warm_pool::{PoolOpLease, WarmPoolStatus};

use super::ports::{PoolStore, PoolTargetRecord, WarmPoolV2Error};
use crate::telemetry::evidence::Stamp;

/// The lease must still run at least half its duration when the provider is called.
pub(crate) const MIN_REMAINING_MS: i64 = PoolOpLease::LEASE_DURATION.as_millis() as i64 / 2;

/// Why an attempt no longer holds the authority to write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// The durable target could not be read.
    ReadFailed,
    TargetAbsent,
    /// The retirement tombstone is written.
    Retired,
    /// Retirement owns the target and removes its provider objects.
    RetirementStarted,
    /// A later operation's fence is recorded on the target.
    FenceSuperseded,
    /// The target no longer names this lease.
    LeaseReleased,
    /// This lease ends too soon to cover the provider call.
    LeaseLapsing,
    /// Another reconcile's permit is still recorded on the target.
    MutationPending,
    /// The target refused the permit for this lease.
    AdmissionRefused,
}

impl Refusal {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::ReadFailed => "read_failed",
            Self::TargetAbsent => "target_absent",
            Self::Retired => "retired",
            Self::RetirementStarted => "retirement_started",
            Self::FenceSuperseded => "fence_superseded",
            Self::LeaseReleased => "lease_released",
            Self::LeaseLapsing => "lease_lapsing",
            Self::MutationPending => "mutation_pending",
            Self::AdmissionRefused => "admission_refused",
        }
    }
}

/// One read of the durable target before the provider, and what it allows.
pub(crate) struct Authority {
    /// The read this authority came from.
    pub(crate) source: &'static str,
    /// `None` while the attempt may write.
    pub(crate) refusal: Option<Refusal>,
    pub(crate) record: Option<PoolTargetRecord>,
    pub(crate) error: Option<WarmPoolV2Error>,
    /// The greatest fence the record names, in its history or its current lease.
    pub(crate) current_fence: Option<u64>,
    /// How long the record's lease still runs on the attempt's pass clock.
    pub(crate) remaining_ms: Option<i64>,
    /// When the read returned.
    pub(crate) read_at: Stamp,
}

impl Authority {
    /// The read after any hold and before permit admission.
    pub(crate) const BEFORE_PROVIDER: &'static str = "store_read_before_provider";
    /// The read after the target refused a permit.
    pub(crate) const AFTER_PERMIT_REFUSAL: &'static str = "store_read_after_permit_refusal";

    /// Read `pool_id`'s target and decide whether `lease` may still write.
    /// `now_ms` is the attempt's pass clock at the read.
    pub(crate) async fn read(
        store: &dyn PoolStore,
        pool_id: &str,
        lease: &PoolOpLease,
        now_ms: i64,
        source: &'static str,
    ) -> Self {
        let read = store.pool_target(pool_id).await;
        let read_at = Stamp::now();
        let (record, error) = match read {
            Ok(record) => (record, None),
            Err(error) => (None, Some(error)),
        };
        let refusal = match &error {
            Some(_) => Some(Refusal::ReadFailed),
            None => decide(record.as_ref(), lease, now_ms).err(),
        };
        Self {
            source,
            refusal,
            current_fence: record.as_ref().map(current_fence),
            remaining_ms: record
                .as_ref()
                .and_then(|record| record.target.op_lease.as_ref())
                .map(|held| held.lease_until_ms.saturating_sub(now_ms)),
            record,
            error,
            read_at,
        }
    }

    /// This authority, refused for `refusal` unless the read already refused.
    pub(crate) fn refused(mut self, refusal: Refusal) -> Self {
        self.refusal = self.refusal.or(Some(refusal));
        self
    }

    /// The verdict's label: `held`, or the refusal.
    pub(crate) fn verdict(&self) -> &'static str {
        self.refusal.map_or("held", Refusal::as_str)
    }
}

/// Whether `lease` still holds `record` at `now_ms`. Terminal and superseding
/// authority is checked before the lease itself.
pub(crate) fn decide(
    record: Option<&PoolTargetRecord>,
    lease: &PoolOpLease,
    now_ms: i64,
) -> Result<(), Refusal> {
    let Some(record) = record else {
        return Err(Refusal::TargetAbsent);
    };
    match record.target.status {
        WarmPoolStatus::Retired => return Err(Refusal::Retired),
        WarmPoolStatus::Removing => return Err(Refusal::RetirementStarted),
        _ => {}
    }
    if current_fence(record) > lease.op_fence {
        return Err(Refusal::FenceSuperseded);
    }
    let Some(held) = record
        .target
        .op_lease
        .as_ref()
        .filter(|held| held.op_id == lease.op_id && held.op_fence == lease.op_fence)
    else {
        return Err(Refusal::LeaseReleased);
    };
    if held.lease_until_ms.saturating_sub(now_ms) < MIN_REMAINING_MS {
        return Err(Refusal::LeaseLapsing);
    }
    Ok(())
}

fn current_fence(record: &PoolTargetRecord) -> u64 {
    let leased = record
        .target
        .op_lease
        .as_ref()
        .map_or(0, |lease| lease.op_fence);
    record.last_op_fence.max(leased)
}
