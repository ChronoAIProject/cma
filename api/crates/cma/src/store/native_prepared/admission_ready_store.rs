//! Select a Ready reservation and retain its last issued receiver fence.
use super::ReadyProofRequest;
use super::{admission::domain, read, ClaimOutcome, MongoSandboxStore, NativePreparedPlan, Record};
use crate::store::sandbox_admission::AdmissionError;
use cma_pools::prepared_ready_age::{
    finish_prepared_ready_search, first_prepared_refresh, plan_prepared_ready_age,
    plan_prepared_ready_claim_step, PreparedReadyClaimStep, PreparedReadyRefresh,
    PreparedReadySearch, PreparedReceiverObservation,
};
use futures_util::TryStreamExt;
use layer2_core::sandbox::SandboxStoreError;
use mongodb::bson::{doc, Bson, Document};

pub(super) struct ReadyCandidate {
    pub(super) record: Record,
    pub(super) row: Document,
    pub(super) warm_token: Document,
    pub(super) warm_receiver_fence: u64,
}

pub(super) enum Candidate {
    Ready(Box<ReadyCandidate>),
    Unavailable(ClaimOutcome),
}

pub(super) async fn ready_candidate(
    store: &MongoSandboxStore,
    desired: &NativePreparedPlan,
    observed_at: &str,
    selection: Option<&crate::store::warm_pools_v2::selection::SelectedPool>,
    session: &mut mongodb::ClientSession,
) -> Result<Candidate, AdmissionError> {
    let now = layer2_core::seconds_from_rfc3339(observed_at)
        .ok_or_else(|| domain(SandboxStoreError::Conflict))?;
    // Each class has a cap of two. Check both for fresh Ready proof or a
    // reservation available for refresh before waiting on a held lease.
    let channel = if desired.machine() {
        Bson::Boolean(true)
    } else {
        doc! {"$ne":true}.into()
    };
    let mut filter = doc! {"kind":"reservation","state":"ready","machine":channel};
    if let Some(pool) = selection {
        filter.insert(
            "record.payload.home.receipt.native_authority.claim.request.pool.config_sha256",
            &pool.id,
        );
    }
    let mut cursor = store
        .native_prepared
        .find(filter)
        .sort(doc! {"_id":1})
        .limit(2)
        .session(&mut *session)
        .await
        .map_err(AdmissionError::Driver)?;
    let candidates = cursor
        .stream(&mut *session)
        .try_collect::<Vec<_>>()
        .await
        .map_err(AdmissionError::Driver)?;
    let mut reason = "miss_no_ready_capacity";
    let mut busy = false;
    let mut stale = None;
    for candidate in candidates {
        let record = read(&candidate).map_err(domain)?;
        if record.plan != *desired {
            reason = "miss_reservation_plan_mismatch";
            continue;
        }
        // Only the readiness proof ages out. A Ready reservation never expires
        // by wall-clock age; the buffer drains it only on a release cutover.
        let updated = layer2_core::seconds_from_rfc3339(&record.payload.updated_at)
            .ok_or_else(|| domain(SandboxStoreError::Conflict))?;
        let proof_age =
            plan_prepared_ready_age(now, updated, store.prepared_health.get().is_some());
        let plan =
            |lease, receiver| plan_prepared_ready_claim_step(proof_age, now, lease, receiver);
        if matches!(
            plan(None, PreparedReceiverObservation::Unread),
            PreparedReadyClaimStep::RefuseProof
        ) {
            reason = "miss_stale_ready_proof";
            continue;
        }
        let until = candidate
            .get_str("lease_until")
            .ok()
            .and_then(layer2_core::seconds_from_rfc3339)
            .ok_or_else(|| domain(super::model::corrupt("prepared lease timestamp is invalid")))?;
        if matches!(
            plan(Some(until), PreparedReceiverObservation::Unread),
            PreparedReadyClaimStep::Busy
        ) {
            busy = true;
            continue;
        }
        let receiver = super::work::ready_receiver_fence(&candidate, record.payload.id.as_str());
        let observed = match receiver {
            Some((token, fence)) => PreparedReceiverObservation::Held { fence, token },
            None => PreparedReceiverObservation::Missing,
        };
        match plan(Some(until), observed) {
            PreparedReadyClaimStep::RefuseReceiver => {
                reason = "miss_prepared_receiver_fence_unavailable";
            }
            PreparedReadyClaimStep::Refresh => {
                reason = "miss_stale_ready_proof";
                stale = Some(match first_prepared_refresh(stale.take()) {
                    PreparedReadyRefresh::Keep(previous) => previous,
                    PreparedReadyRefresh::Record => ReadyProofRequest {
                        id: record.payload.id.clone(),
                        revision: record.payload.revision,
                    },
                });
            }
            PreparedReadyClaimStep::Claim {
                fence: warm_receiver_fence,
                token: warm_token,
            } => {
                return Ok(Candidate::Ready(Box::new(ReadyCandidate {
                    record,
                    row: candidate,
                    warm_token,
                    warm_receiver_fence,
                })));
            }
            PreparedReadyClaimStep::RefuseProof
            | PreparedReadyClaimStep::ReadLease
            | PreparedReadyClaimStep::Busy
            | PreparedReadyClaimStep::ReadReceiver => {
                reason = "miss_prepared_receiver_fence_unavailable";
            }
        }
    }
    Ok(Candidate::Unavailable(
        match finish_prepared_ready_search(stale, busy, reason) {
            PreparedReadySearch::Refresh(expected) => ClaimOutcome::NeedsHealth(expected),
            PreparedReadySearch::Busy => ClaimOutcome::Busy,
            PreparedReadySearch::Miss(reason) => ClaimOutcome::Miss(reason),
        },
    ))
}
