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
//! A permit is cleared only once its reconcile can no longer change provider
//! state, never because a lease ended:
//!
//! - its attempt returned and the provider answered every template or pool
//!   create the attempt sent: it applied the create, refused it outright, or a
//!   later read found the object. Native pool writes are sent once, never
//!   resent, and a pool patch names the pool's UID and resource version, so it
//!   cannot recreate a removed pool;
//! - or a later pass finds the pool carrying the permit's fence, so the
//!   reconcile's last mutation applied, while no other member holds the
//!   permit's lease. This member's own earlier pass has always ended.
//!
//! An attempt that is cancelled, loses its member or returns before a create
//! is answered keeps its permit, and the pool does not begin removal until the
//! provider shows that reconcile applied. A kept permit is reported each pass.
use std::sync::atomic::{AtomicU64, Ordering};

use layer2_core::warm_pool::{PermitAdmission, PoolMutationPermit, PoolOpLease};
use layer3_adapter::agent_sandbox::PoolReconcileTrace;
use tokio::time::Instant;

use super::super::commit_events::{LeasedAttempt, ProviderAttempt, RecordAttempt};
use super::super::custody::{Authority, Refusal, MIN_REMAINING_MS};
use super::super::ports::{
    MutationRequest, PoolControlError, PoolReconcile, PoolTargetRecord, WarmPoolV2Error,
};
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
        let authority = Authority::read(
            store,
            pool_id,
            lease,
            clock.now(),
            Authority::BEFORE_PROVIDER,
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
            let source = Authority::AFTER_PERMIT_REFUSAL;
            let reread = Authority::read(store, pool_id, lease, clock.now(), source).await;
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
            self.resolve_pending(pool_id, current, &pending, member, clock.now())
                .await?;
            return Ok(Converge::Busy);
        }
        permit_event("admitted", pool_id, &permit, None, None, None);
        // The admission write may itself have used the lease: dispatch only
        // with the margin still left on a clock read after it returned.
        let remaining = lease.lease_until_ms.saturating_sub(clock.now());
        if remaining < MIN_REMAINING_MS {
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
        if let Some(create) = trace.create_unanswered {
            permit_event("kept", pool_id, permit, None, Some(create.as_str()), None);
            return "kept_create_unanswered";
        }
        match self.store.settle_mutation(pool_id, &permit.permit_id).await {
            Ok(true) => "settled",
            // Another pass already found this reconcile applied and cleared it.
            Ok(false) => "settled_elsewhere",
            Err(error) => {
                let reason = error.to_string();
                permit_event("kept", pool_id, permit, None, Some(reason.as_str()), None);
                "kept_settle_failed"
            }
        }
    }

    /// Whether `record`'s removal must wait for a recorded permit. A permit
    /// whose reconcile the provider shows applied is cleared first.
    pub(super) async fn removal_waits(
        &self,
        record: &PoolTargetRecord,
        member: &str,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2Error> {
        let pool_id = record.target.pool_id.as_str();
        let Some(pending) = self.store.mutation_permit(pool_id).await? else {
            return Ok(false);
        };
        let resolved = self
            .resolve_pending(pool_id, Some(record), &pending, member, now_ms)
            .await?;
        Ok(!resolved)
    }

    /// Clear `pending` once the provider shows its reconcile applied and no
    /// other member still holds its lease; otherwise report it as pending.
    /// An unread target counts as still held.
    async fn resolve_pending(
        &self,
        pool_id: &str,
        record: Option<&PoolTargetRecord>,
        pending: &PoolMutationPermit,
        member: &str,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2Error> {
        let holder_live = pending.owner_member != member
            && record.is_none_or(|record| {
                record.target.op_lease.as_ref().is_some_and(|lease| {
                    lease.op_id == pending.op_id
                        && lease.op_fence == pending.op_fence
                        && lease.lease_until_ms > now_ms
                })
            });
        let observed = self.control.observe(pool_id);
        let provider_fence = observed.and_then(|observed| observed.op_fence);
        let applied = observed.is_some_and(|observed| {
            !observed.deleting && provider_fence.is_some_and(|fence| fence >= pending.op_fence)
        });
        let resolved = !holder_live
            && applied
            && self
                .store
                .settle_mutation(pool_id, &pending.permit_id)
                .await?;
        let event = if resolved { "resolved" } else { "pending" };
        permit_event(
            event,
            pool_id,
            pending,
            Some(holder_live),
            None,
            provider_fence,
        );
        Ok(resolved)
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
