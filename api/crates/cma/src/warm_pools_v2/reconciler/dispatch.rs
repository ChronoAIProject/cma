//! Provider dispatch of a leased reconcile, ordered with pool retirement.
//!
//! After any qualification hold an attempt reads its target and refuses
//! early, writing nothing, unless the target still names its lease
//! (`custody`). It then records a mutation permit on the target row before its
//! first provider mutation, creation of an absent pool included. Admission and
//! the target's Removing and Retired edges are writes to the same row on the
//! primary, so they are ordered across members: once removal commits no permit
//! is admitted and the attempt reaches no provider, and while a permit is
//! recorded removal cannot commit. A refused admission writes nothing.
//!
//! Only the admitted attempt clears its permit, by its exact id, and only on
//! definitive completion: its reconcile returned and the provider answered
//! every create it sent, NetworkPolicy, template or pool, by applying it or
//! refusing it outright. A proven connection failure establishes that a create
//! was never sent. Native pool writes are sent once, never resent, and a
//! pool patch names the pool's UID and resource version, so it cannot recreate
//! a removed pool. Nothing else clears a permit: not a lease's end, not a pool
//! that carries the permit's fence (a renewed lease keeps its fence, so the
//! pool may have carried it before the permit), and not an object of the same
//! name (a read cannot show which write created it).
//!
//! An attempt that is cancelled, loses its member, returns before a create is
//! answered or fails to clear its permit keeps it. The pool then admits no
//! other reconcile and does not begin removal; every pass that meets the
//! permit reports `waiting_mutation` with the permit's identity.
use std::sync::atomic::{AtomicU64, Ordering};

use cma_pools::custody::{has_provider_margin, remaining_ms, Refusal, MIN_REMAINING_MS};
use layer2_core::warm_pool::{PermitAdmission, PoolMutationPermit, PoolOpLease};
use layer3_adapter::agent_sandbox::PoolReconcileTrace;
use tokio::time::Instant;

use super::super::commit_events::{LeasedAttempt, ProviderAttempt, RecordAttempt};
use super::super::ports::{
    MutationRequest, PoolControlError, PoolReconcile, PoolStore, PoolTargetRecord, WarmPoolV2Error,
};
use super::super::ProviderAuthority;
use super::{Converge, PoolTargetReconciler};
use crate::telemetry::evidence::{process, Stamp};

/// With the process incarnation, makes every permit id unique.
static NEXT_PERMIT: AtomicU64 = AtomicU64::new(0);

/// An attempt's pass clock: the pass's `now_ms`, advanced by the time spent
/// since `started`, read afresh after every await that precedes a decision.
#[derive(Clone, Copy)]
pub(super) struct PassClock {
    pub(super) now_ms: i64,
    pub(super) started: Instant,
}

impl PassClock {
    fn now(self) -> i64 {
        let elapsed = i64::try_from(self.started.elapsed().as_millis()).unwrap_or(i64::MAX);
        self.now_ms.saturating_add(elapsed)
    }
}

async fn read_provider_authority(
    store: &dyn PoolStore,
    pool_id: &str,
    lease: &PoolOpLease,
    now_ms: i64,
    source: &'static str,
) -> ProviderAuthority {
    let read = store.pool_target(pool_id).await;
    let read_at = Stamp::now();
    ProviderAuthority::read(read, read_at, source, lease, now_ms, |record| {
        (&record.target, record.last_op_fence)
    })
}

impl PoolTargetReconciler {
    /// Admit, dispatch and record one leased reconcile.
    pub(super) async fn dispatch(
        &self,
        lease: &PoolOpLease,
        request: &PoolReconcile,
        attempt: &LeasedAttempt<'_>,
        member: &str,
        clock: PassClock,
    ) -> Result<Converge, WarmPoolV2Error> {
        let pool_id = attempt.pool_id;
        let store = &*self.store;
        let mut trace = PoolReconcileTrace::default();
        let unattempted = ProviderAttempt::NotAttempted;
        let unexecuted = RecordAttempt::Unexecuted;
        let authority = read_provider_authority(
            store,
            pool_id,
            lease,
            clock.now(),
            ProviderAuthority::BEFORE_PROVIDER,
        )
        .await;
        if authority.refusal.is_some() {
            attempt.completed(unattempted, &trace, unexecuted, &authority, "not_requested");
            return authority.error.map_or(Ok(Converge::Superseded), Err);
        }
        let identity = process();
        let sequence = NEXT_PERMIT.fetch_add(1, Ordering::Relaxed);
        let permit = PoolMutationPermit {
            permit_id: format!("{}:{sequence}", identity.incarnation),
            op_id: lease.op_id.clone(),
            op_fence: lease.op_fence,
            owner_member: member.to_owned(),
            admitted_at_ms: clock.now(),
            target_replicas: request.target_replicas,
        };
        let admission = MutationRequest {
            pool_id,
            lease,
            permit: &permit,
            margin_ms: MIN_REMAINING_MS,
            now_ms: permit.admitted_at_ms,
        };
        let refusal = match store.admit_mutation(&admission).await? {
            PermitAdmission::Admitted => None,
            PermitAdmission::Pending(pending) => Some((Refusal::MutationPending, Some(pending))),
            PermitAdmission::Refused => Some((Refusal::AdmissionRefused, None)),
        };
        if let Some((refusal, pending)) = refusal {
            let source = ProviderAuthority::AFTER_PERMIT_REFUSAL;
            let reread = read_provider_authority(store, pool_id, lease, clock.now(), source).await;
            let refused = reread.refused(refusal);
            let label = if pending.is_some() {
                "pending"
            } else {
                "refused"
            };
            attempt.completed(unattempted, &trace, unexecuted, &refused, label);
            if let Some(error) = refused.error {
                return Err(error);
            }
            let Some(pending) = pending else {
                return Ok(Converge::Superseded);
            };
            let current = refused.record.as_ref();
            self.report_pending(pool_id, current, &pending, clock.now());
            return Ok(Converge::WaitingForMutation);
        }
        permit_event("admitted", pool_id, &permit, None, None, None);
        // The admission write may itself have used the lease: dispatch only
        // with the margin still left on a clock read after it returned.
        let remaining = remaining_ms(lease.lease_until_ms, clock.now());
        if !has_provider_margin(remaining) {
            store.settle_mutation(pool_id, &permit.permit_id).await?;
            let mut lapsing = authority.refused(Refusal::LeaseLapsing);
            lapsing.remaining_ms = Some(remaining);
            attempt.completed(unattempted, &trace, unexecuted, &lapsing, "released_unused");
            return Ok(Converge::Busy);
        }
        let dispatched = self.control.reconcile(request, &mut trace).await;
        let settled = self.settle(pool_id, &permit, &trace).await;
        let (binding, failure) = match dispatched {
            Ok(binding) => (Some(binding), None),
            Err(PoolControlError::Superseded) => {
                // Read-only: the refused attempt writes nothing durable.
                let refused = ProviderAttempt::Superseded;
                attempt.completed(refused, &trace, unexecuted, &authority, settled);
                attempt.observe_durable_target(store).await;
                return Ok(Converge::Superseded);
            }
            Err(PoolControlError::Unavailable(reason)) => (None, Some(reason)),
        };
        let recorded = store
            .record_reconcile(
                pool_id,
                lease,
                binding.as_ref(),
                failure.as_deref(),
                clock.now_ms,
            )
            .await?;
        let provider = if failure.is_some() {
            ProviderAttempt::Unavailable
        } else {
            ProviderAttempt::Applied
        };
        let record = if recorded {
            RecordAttempt::Recorded
        } else {
            RecordAttempt::StaleFence
        };
        attempt.completed(provider, &trace, record, &authority, settled);
        Ok(match (recorded, failure) {
            (false, _) => Converge::Superseded,
            (true, None) => Converge::Applied,
            (true, Some(reason)) => Converge::Failed(reason),
        })
    }

    /// Clear the attempt's permit unless a create it sent is unanswered.
    async fn settle(
        &self,
        pool_id: &str,
        permit: &PoolMutationPermit,
        trace: &PoolReconcileTrace,
    ) -> &'static str {
        if !trace.creates_unanswered.is_empty() {
            let unanswered: Vec<&str> = trace
                .creates_unanswered
                .iter()
                .map(|create| create.as_str())
                .collect();
            let unanswered = unanswered.join(",");
            permit_event(
                "kept",
                pool_id,
                permit,
                None,
                Some(unanswered.as_str()),
                None,
            );
            return "kept_create_unanswered";
        }
        match self.store.settle_mutation(pool_id, &permit.permit_id).await {
            Ok(true) => "settled",
            // Only this attempt clears its permit, so the row held none.
            Ok(false) => "settle_found_none",
            Err(error) => {
                let reason = error.to_string();
                permit_event("kept", pool_id, permit, None, Some(reason.as_str()), None);
                "kept_settle_failed"
            }
        }
    }

    /// Whether `record`'s removal must wait for a recorded permit. It waits
    /// for as long as the permit is recorded, and reports it on every pass.
    pub(super) async fn removal_waits(
        &self,
        record: &PoolTargetRecord,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2Error> {
        let pool_id = record.target.pool_id.as_str();
        let Some(pending) = self.store.mutation_permit(pool_id).await? else {
            return Ok(false);
        };
        self.report_pending(pool_id, Some(record), &pending, now_ms);
        Ok(true)
    }

    /// Report a permit another attempt still holds. `holder_live` says
    /// whether the target still names the permit's unexpired lease (`None`
    /// when unread); the provider's fence is context, never a release.
    fn report_pending(
        &self,
        pool_id: &str,
        record: Option<&PoolTargetRecord>,
        pending: &PoolMutationPermit,
        now_ms: i64,
    ) {
        let holder_live = record.map(|record| {
            record.target.op_lease.as_ref().is_some_and(|lease| {
                lease.op_id == pending.op_id
                    && lease.op_fence == pending.op_fence
                    && lease.lease_until_ms > now_ms
            })
        });
        let provider_fence = self
            .control
            .observe(pool_id)
            .and_then(|observed| observed.op_fence);
        permit_event(
            "pending",
            pool_id,
            pending,
            holder_live,
            None,
            provider_fence,
        );
    }
}

/// One permit transition, joinable to its attempt by pool, operation and fence.
fn permit_event(
    event: &'static str,
    pool_id: &str,
    permit: &PoolMutationPermit,
    holder_live: Option<bool>,
    kept_because: Option<&str>,
    provider_op_fence: Option<u64>,
) {
    let at = Stamp::now();
    let identity = process();
    tracing::info!(
        pool_id = %pool_id,
        permit = event,
        permit_id = %permit.permit_id,
        permit_op_id = %permit.op_id,
        permit_op_fence = permit.op_fence,
        permit_owner_member = %permit.owner_member,
        permit_admitted_at_ms = permit.admitted_at_ms,
        permit_target_replicas = permit.target_replicas,
        holder_live,
        kept_because,
        provider_op_fence,
        observed_at_ms = at.at_ms,
        observed_mono_ns = at.mono_ns,
        pod = %identity.pod,
        pod_uid = %identity.pod_uid(),
        incarnation = %identity.incarnation,
        "wpv2_mutation_permit"
    );
}
