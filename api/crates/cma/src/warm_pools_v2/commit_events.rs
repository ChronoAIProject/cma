//! Structured records of Warm Pool v2 edges after their writes are confirmed.
//!
//! Each event names the winning durable edge, the operation and fence that
//! held it, the provider identities it binds, and the process that observed
//! it. A replay or lost write reports its own disposition, never another
//! attempt's result.
use layer2_core::warm_pool::{LaneCandidateRelease, LaneRelease, WarmPoolStatus};
use layer3_adapter::agent_sandbox::{PoolReconcileTrace, PoolWriteDecision};

use super::custody::Authority;
use super::ports::{PoolStore, PoolTargetRecord};
use crate::{
    sandbox::provision_pool_v2::ProvisionPoolV2Request,
    store::{
        outbox_debts::{Origin, PoolClaimCleanupPayload, PoolClaimSettlement, WriteDisposition},
        warm_pools_v2::{
            adapter_contract::{CachedPoolView, DetachedHomeAuthority},
            ClaimGuardReceipt, LanePromotionOutcome,
        },
    },
};
use cma_core_store::process_evidence::{process, Stamp};

/// The operator's selection and predecessor disable committed together.
pub(crate) fn pool_selected(
    target: &layer2_core::warm_pool::WarmPoolTarget,
    operator: &str,
    disabled_pool: Option<&layer1_public::rest::admin::warm_pools::DisabledWarmPool>,
) {
    tracing::info!(pool_id = %target.pool_id, runtime = %target.lane().as_str(),
                        operator = %operator, disabled_pool_id = disabled_pool.map(|p| p.id.as_str()),
                        disabled_cpu_millis = disabled_pool.map(|p|p.cpu_millis),
                        disabled_memory_mib = disabled_pool.map(|p|p.memory_mib),
                        disabled_target_replicas = disabled_pool.map(|p|p.target_replicas),
                        disabled_ready_replicas = disabled_pool.and_then(|p|p.ready_replicas),
                        "warm_pool_v2_selection_committed");
}

/// A winning expiry abort withdrew the lane's candidate.
pub(crate) fn candidate_expired(lane: &LaneRelease, candidate: &LaneCandidateRelease) {
    let at = Stamp::now();
    let identity = process();
    let (op_id, op_fence) = lane
        .op_lease
        .as_ref()
        .map_or(("", 0), |lease| (lease.op_id.as_str(), lease.op_fence));
    tracing::info!(
        lane = %lane.lane.as_str(),
        pool_id = %candidate.pool_id,
        target_image = %candidate.target_image,
        release_seq = lane.release_seq,
        deadline_at_ms = candidate.deadline_at_ms,
        op_id = %op_id,
        op_fence,
        committed_at_utc = %at.utc(),
        committed_mono_ns = at.mono_ns,
        pod = %identity.pod,
        pod_uid = %identity.pod_uid(),
        incarnation = %identity.incarnation,
        "warm_pool_v2_candidate_expired"
    );
}

/// The winning promotion transaction committed.
pub(crate) fn promotion_committed(outcome: &LanePromotionOutcome) {
    let identity = process();
    let superseded = outcome
        .superseded_pool_id
        .as_deref()
        .filter(|old| *old != outcome.promoted_pool_id)
        .unwrap_or_default();
    tracing::info!(
        lane = %outcome.lane.release.lane.as_str(),
        pool_id = %outcome.promoted_pool_id,
        superseded_pool_id = %superseded,
        op_id = %outcome.op_id.as_deref().unwrap_or_default(),
        op_fence = outcome.op_fence.unwrap_or_default(),
        release_seq_before = outcome.release_seq_before,
        release_seq_after = outcome.lane.release.release_seq,
        txn_started_at_utc = %outcome.txn.started.utc(),
        txn_committed_at_utc = %outcome.txn.committed.utc(),
        txn_started_mono_ns = outcome.txn.started.mono_ns,
        txn_committed_mono_ns = outcome.txn.committed.mono_ns,
        pod = %identity.pod,
        pod_uid = %identity.pod_uid(),
        incarnation = %identity.incarnation,
        "warm_pool_v2_promotion_committed"
    );
}

/// The provider definition a cold Create waits for became visible.
pub(crate) fn cold_definition_ready(
    req: &ProvisionPoolV2Request,
    pool_id: &str,
    view: &CachedPoolView,
    selection: &'static str,
) {
    let at = Stamp::now();
    let identity = process();
    tracing::info!(
        sandbox_id = %req.ctx.sandbox_id.as_str(),
        op_id = %req.ctx.lease.op_id,
        op_fence = req.ctx.lease.op_fence,
        runtime_generation = req.ctx.runtime_generation,
        pool_id = %pool_id,
        // A v2 pool's cached identity is its binding's definition digest.
        config_sha256 = %view.pool_id,
        template_name = %view.template_name,
        definition_selection = selection,
        observed_at_utc = %at.utc(),
        observed_at_ms = at.at_ms,
        observed_mono_ns = at.mono_ns,
        pod = %identity.pod,
        pod_uid = %identity.pod_uid(),
        incarnation = %identity.incarnation,
        "wpv2.cold_definition_ready"
    );
}

/// Txn 1 committed (or replayed) the claim guard for one Create attempt.
pub(crate) fn claim_guard_committed(
    req: &ProvisionPoolV2Request,
    receipt: &ClaimGuardReceipt,
    selection_outcome: &'static str,
    attempt: usize,
) {
    let at = Stamp::now();
    let identity = process();
    tracing::info!(
        sandbox_id = %req.ctx.sandbox_id.as_str(),
        // The Create operation, as `wpv2.cold_definition_ready` names it.
        create_op_id = %req.ctx.lease.op_id,
        create_op_fence = req.ctx.lease.op_fence,
        runtime_generation = req.ctx.runtime_generation,
        attempt,
        // The guard's own authority, as Txn 2 and cleanup record it.
        op_id = %receipt.op_id,
        op_fence = receipt.op_fence,
        claim_key = %receipt.claim_key,
        claim_name = %receipt.claim_name,
        pool_id = %receipt.pool_id,
        debt_key = %receipt.debt_key,
        selection_outcome = %selection_outcome,
        guard_replayed = receipt.replayed,
        promoted_from_preparing = receipt.promoted_from_preparing,
        committed_at_utc = %at.utc(),
        committed_at_ms = at.at_ms,
        committed_mono_ns = at.mono_ns,
        pod = %identity.pod,
        pod_uid = %identity.pod_uid(),
        incarnation = %identity.incarnation,
        "warm_pool_v2_claim_guard_committed"
    );
}

/// Txn 2 committed the adoption and detached the claim's lease.
pub(crate) fn adoption_detach_committed(
    req: &ProvisionPoolV2Request,
    receipt: &ClaimGuardReceipt,
    authority: &DetachedHomeAuthority,
    selection_outcome: &'static str,
    decremented_pool_id: Option<&str>,
) {
    let at = Stamp::now();
    let identity = process();
    // A replayed Txn 2 finds the lease already detached by this claim's
    // earlier commit, whose own record names that decrement.
    let decrement = if decremented_pool_id.is_some() {
        "decremented"
    } else {
        "already_detached"
    };
    tracing::info!(
        sandbox_id = %req.ctx.sandbox_id.as_str(),
        create_op_id = %req.ctx.lease.op_id,
        create_op_fence = req.ctx.lease.op_fence,
        runtime_generation = req.ctx.runtime_generation,
        pool_id = %receipt.pool_id,
        adopted_pool_id = %authority.pool_id,
        claim_key = %receipt.claim_key,
        claim_name = %authority.claim_name,
        claim_uid = %authority.claim_uid,
        member_name = %authority.sandbox_name,
        member_uid = %authority.sandbox_uid,
        pvc_name = %authority.pvc_name,
        pvc_uid = %authority.pvc_uid,
        op_id = %receipt.op_id,
        op_fence = receipt.op_fence,
        selection_outcome = %selection_outcome,
        guard_replayed = receipt.replayed,
        decrement_disposition = %decrement,
        lease_decremented = decremented_pool_id.is_some(),
        decremented_pool_id = %decremented_pool_id.unwrap_or_default(),
        committed_at_utc = %at.utc(),
        committed_at_ms = at.at_ms,
        committed_mono_ns = at.mono_ns,
        pod = %identity.pod,
        pod_uid = %identity.pod_uid(),
        incarnation = %identity.incarnation,
        "warm_pool_v2_adoption_detach_committed"
    );
}

/// A PoolClaimCleanup settlement transaction committed with this disposition.
pub(crate) fn pool_claim_cleanup_settled(
    payload: &PoolClaimCleanupPayload,
    origin: Option<&Origin>,
    debt_key: &str,
    evidence_id: &str,
    settlement: &PoolClaimSettlement,
) {
    let at = Stamp::now();
    let identity = process();
    let (disposition, debt_status) = match &settlement.disposition {
        WriteDisposition::Applied(status) => ("applied", status.as_str()),
        WriteDisposition::Superseded => ("superseded", "unchanged"),
    };
    tracing::info!(
        claim_key = %payload.claim_key,
        claim_name = %payload.claim_name,
        pool_id = %payload.pool_id,
        sandbox_id = %payload.sandbox_id,
        op_id = %origin.map_or("", |origin| origin.op_id.as_str()),
        op_fence = origin.map_or(0, |origin| origin.op_fence),
        debt_key = %debt_key,
        disposition = %disposition,
        debt_status = %debt_status,
        provider_absent = true,
        evidence_id = %evidence_id,
        lease_removed = settlement.decremented_pool_id.is_some(),
        lease_decremented = settlement.decremented_pool_id.is_some(),
        completed_at_utc = %at.utc(),
        completed_mono_ns = at.mono_ns,
        pod = %identity.pod,
        pod_uid = %identity.pod_uid(),
        incarnation = %identity.incarnation,
        "warm_pool_v2_pool_claim_cleanup_settled"
    );
}

/// A fenced status edge on one pool target committed.
pub(crate) fn pool_transition_committed(
    record: &PoolTargetRecord,
    from: WarmPoolStatus,
    to: WarmPoolStatus,
    op: Option<(&str, u64)>,
) {
    let at = Stamp::now();
    let identity = process();
    let binding = record.binding.as_ref();
    let target = &record.target;
    tracing::info!(
        pool_id = %target.pool_id,
        mode = %target.mode.as_str(),
        from = %from.as_str(),
        to = %to.as_str(),
        op_id = %op.map_or("", |(op_id, _)| op_id),
        op_fence = op.map_or(0, |(_, op_fence)| op_fence),
        active_claims = target.active_claims,
        last_detached_at_ms = target.last_detached_at_ms,
        pool_name = %binding.map_or("", |binding| binding.name.as_str()),
        pool_uid = %binding.map_or("", |binding| binding.uid.as_str()),
        template_name = %binding.map_or("", |binding| binding.template_name.as_str()),
        template_uid = %binding.map_or("", |binding| binding.template_uid.as_str()),
        committed_at_utc = %at.utc(),
        committed_at_ms = at.at_ms,
        committed_mono_ns = at.mono_ns,
        pod = %identity.pod,
        pod_uid = %identity.pod_uid(),
        incarnation = %identity.incarnation,
        "warm_pool_v2_pool_transition_committed"
    );
}

/// What the provider did with one leased reconcile attempt after FP5.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProviderAttempt {
    /// The durable authority read refused first; the provider was not called.
    NotAttempted,
    /// The provider refused the attempt's fence; the trace says why.
    Superseded,
    /// The provider now carries this attempt's target.
    Applied,
    /// The provider was unreachable or refused the request.
    Unavailable,
}

impl ProviderAttempt {
    /// The disposition the provider's own decision supports. A refusal the
    /// provider did not attribute is reported as unobserved, never as stale.
    fn disposition(self, trace: &PoolReconcileTrace) -> &'static str {
        match (self, trace.pool.as_ref()) {
            (Self::NotAttempted, _) => "not_attempted",
            (Self::Superseded, Some(PoolWriteDecision::RefusedStaleFence { .. })) => {
                if trace.writes_attempted.is_empty() {
                    "stale_refused_before_write"
                } else {
                    "stale_refused_after_provider_writes"
                }
            }
            (Self::Superseded, Some(PoolWriteDecision::RefusedDeleting { .. })) => {
                "refused_deleting"
            }
            (Self::Superseded, _) => "superseded_unobserved",
            (Self::Applied, Some(PoolWriteDecision::Unchanged { .. })) => "unchanged",
            (Self::Applied, _) => "applied",
            (Self::Unavailable, _) => "unavailable",
        }
    }
}

/// The durable record of a leased reconcile attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RecordAttempt {
    /// No durable write was attempted: the authority read or the provider
    /// refused first.
    Unexecuted,
    /// The fenced record write applied.
    Recorded,
    /// A newer fence owned the record; the write applied nothing.
    StaleFence,
}

impl RecordAttempt {
    fn as_str(self) -> &'static str {
        match self {
            Self::Unexecuted => "unexecuted",
            Self::Recorded => "recorded",
            Self::StaleFence => "stale_fence",
        }
    }
}

/// One leased reconcile attempt: the operation holding the pool's lease and
/// the qualification hold it resumed from, when one held it.
pub(crate) struct LeasedAttempt<'a> {
    pub(crate) pool_id: &'a str,
    pub(crate) op_id: &'a str,
    pub(crate) op_fence: u64,
    pub(crate) hold_id: Option<u64>,
}

impl LeasedAttempt<'_> {
    /// The attempt's authority, permit, provider and durable outcomes.
    /// Authority fields are the durable target as the named read found it;
    /// `permit` is what became of the attempt's provider mutation permit.
    /// Provider fields are the values the adapter read when it decided; a
    /// value it did not read is absent.
    pub(crate) fn completed(
        &self,
        provider: ProviderAttempt,
        trace: &PoolReconcileTrace,
        record: RecordAttempt,
        authority: &Authority,
        permit: &'static str,
    ) {
        let at = Stamp::now();
        let identity = process();
        let decision = trace.pool.as_ref();
        let held_fence = match decision {
            Some(PoolWriteDecision::RefusedStaleFence { held_fence, .. }) => Some(*held_fence),
            _ => None,
        };
        let durable = authority.record.as_ref();
        let lease = durable.and_then(|record| record.target.op_lease.as_ref());
        tracing::info!(
            pool_id = %self.pool_id,
            op_id = %self.op_id,
            op_fence = self.op_fence,
            hold_id = self.hold_id,
            authority_source = authority.source,
            authority = authority.verdict(),
            authority_status = durable.map(|record| record.target.status.as_str()),
            authority_revision = durable.map(|record| record.revision),
            authority_last_op_fence = durable.map(|record| record.last_op_fence),
            authority_lease_op_id = lease.map(|lease| lease.op_id.as_str()),
            authority_lease_op_fence = lease.map(|lease| lease.op_fence),
            authority_current_fence = authority.current_fence,
            authority_remaining_ms = authority.remaining_ms,
            authority_error = authority.error.as_ref().map(ToString::to_string),
            authority_read_mono_ns = authority.read_at.mono_ns,
            permit,
            provider_disposition = %provider.disposition(trace),
            pool_write_decision = decision.map(PoolWriteDecision::as_str),
            provider_pool_uid = decision.and_then(PoolWriteDecision::pool_uid),
            provider_held_fence = held_fence,
            provider_observed_fence = decision.and_then(PoolWriteDecision::observed_fence),
            provider_writes_attempted = %trace.writes_label(),
            provider_write_count = trace.writes_attempted.len(),
            record_disposition = %record.as_str(),
            observed_at_utc = %at.utc(),
            observed_at_ms = at.at_ms,
            observed_mono_ns = at.mono_ns,
            pod = %identity.pod,
            pod_uid = %identity.pod_uid(),
            incarnation = %identity.incarnation,
            "wpv2_fp5_provider_attempt_completed"
        );
    }

    /// Read the durable target after a provider refusal, without writing it.
    /// The read is its own event, named by source and time, so it is never
    /// taken for the provider's decision.
    pub(crate) async fn observe_durable_target(&self, store: &dyn PoolStore) {
        let read_started = Stamp::now();
        let read = store.pool_target(self.pool_id).await;
        let at = Stamp::now();
        let identity = process();
        let record = read.as_ref().ok().and_then(Option::as_ref);
        let outcome = match &read {
            Ok(Some(_)) => "found",
            Ok(None) => "absent",
            Err(_) => "read_failed",
        };
        let target = record.map(|record| &record.target);
        let lease = target.and_then(|target| target.op_lease.as_ref());
        tracing::info!(
            pool_id = %self.pool_id,
            op_id = %self.op_id,
            op_fence = self.op_fence,
            hold_id = self.hold_id,
            source = "store_read_after_provider_refusal",
            outcome = %outcome,
            error = read.as_ref().err().map(ToString::to_string),
            status = target.map(|target| target.status.as_str()),
            revision = record.map(|record| record.revision),
            last_op_fence = record.map(|record| record.last_op_fence),
            release_seq = target.map(|target| target.release_seq),
            lease_op_id = lease.map(|lease| lease.op_id.as_str()),
            lease_op_fence = lease.map(|lease| lease.op_fence),
            read_started_mono_ns = read_started.mono_ns,
            observed_at_utc = %at.utc(),
            observed_at_ms = at.at_ms,
            observed_mono_ns = at.mono_ns,
            pod = %identity.pod,
            pod_uid = %identity.pod_uid(),
            incarnation = %identity.incarnation,
            "wpv2_fp5_durable_target_observed"
        );
    }
}
