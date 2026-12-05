//! Select a Ready reservation and retain its last issued receiver fence.
use super::{
    domain, read, AdmissionError, ClaimOutcome, MongoSandboxStore, NativePreparedPlan, Record,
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
    session: &mut mongodb::ClientSession,
) -> Result<Candidate, AdmissionError> {
    let now = layer2_core::seconds_from_rfc3339(observed_at)
        .ok_or_else(|| domain(SandboxStoreError::Conflict))?;
    // Each class has a cap of two. Check both before declaring a busy miss:
    // one health probe must not hide another exact, available reservation.
    let channel = if desired.machine() {
        Bson::Boolean(true)
    } else {
        doc! {"$ne":true}.into()
    };
    let mut cursor = store
        .native_prepared
        .find(doc! {"kind":"reservation","state":"ready","machine":channel})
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
        let updated = layer2_core::seconds_from_rfc3339(&record.payload.updated_at)
            .ok_or_else(|| domain(SandboxStoreError::Conflict))?;
        let created = layer2_core::seconds_from_rfc3339(&record.payload.created_at)
            .ok_or_else(|| domain(SandboxStoreError::Conflict))?;
        let proof_expired = now.saturating_sub(updated) > 45;
        if updated > now || (proof_expired && store.prepared_health.get().is_none()) {
            reason = "miss_stale_ready_proof";
            continue;
        }
        if now.saturating_sub(created) >= super::super::planning::MAX_AGE_SECONDS {
            reason = "miss_expired_reservation";
            continue;
        }
        let until = candidate
            .get_str("lease_until")
            .ok()
            .and_then(layer2_core::seconds_from_rfc3339)
            .ok_or_else(|| {
                domain(super::super::model::corrupt(
                    "prepared lease timestamp is invalid",
                ))
            })?;
        if until > now {
            busy = true;
            continue;
        }
        let Some((warm_token, warm_receiver_fence)) =
            super::super::work::ready_receiver_fence(&candidate, record.payload.id.as_str())
        else {
            reason = "miss_prepared_receiver_fence_unavailable";
            continue;
        };
        if proof_expired {
            stale.get_or_insert_with(|| super::super::ReadyProofRequest {
                id: record.payload.id.clone(),
                revision: record.payload.revision,
            });
            continue;
        }
        return Ok(Candidate::Ready(Box::new(ReadyCandidate {
            record,
            row: candidate,
            warm_token,
            warm_receiver_fence,
        })));
    }
    Ok(Candidate::Unavailable(if busy {
        ClaimOutcome::Busy
    } else if let Some(expected) = stale {
        ClaimOutcome::NeedsHealth(expected)
    } else {
        ClaimOutcome::Miss(reason)
    }))
}
