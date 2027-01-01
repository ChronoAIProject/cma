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
use cma_pools::custody::{current_fence, remaining_ms};
use layer2_core::warm_pool::PoolOpLease;

pub(crate) use cma_pools::custody::{Refusal, MIN_REMAINING_MS};

use super::ports::{PoolStore, PoolTargetRecord, WarmPoolV2Error};
use cma_core_store::process_evidence::Stamp;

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
            current_fence: record
                .as_ref()
                .map(|record| current_fence(record.last_op_fence, record.target.op_lease.as_ref())),
            remaining_ms: record
                .as_ref()
                .and_then(|record| record.target.op_lease.as_ref())
                .map(|held| remaining_ms(held.lease_until_ms, now_ms)),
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

/// Project the durable row to the facts used by the custody rule.
pub(crate) fn decide(
    record: Option<&PoolTargetRecord>,
    lease: &PoolOpLease,
    now_ms: i64,
) -> Result<(), Refusal> {
    cma_pools::custody::decide(
        record.map(|record| (&record.target, record.last_op_fence)),
        lease,
        now_ms,
    )
}
