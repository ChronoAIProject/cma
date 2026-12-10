//! Select a Ready reservation and retain its last issued receiver fence.
use super::ReadyProofRequest;
use super::{admission::domain, read, ClaimOutcome, MongoSandboxStore, NativePreparedPlan, Record};
use crate::store::sandbox_admission::AdmissionError;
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
        let proof_expired = now.saturating_sub(updated) > 45;
        if updated > now || (proof_expired && store.prepared_health.get().is_none()) {
            reason = "miss_stale_ready_proof";
            continue;
        }
        let until = candidate
            .get_str("lease_until")
            .ok()
            .and_then(layer2_core::seconds_from_rfc3339)
            .ok_or_else(|| domain(super::model::corrupt("prepared lease timestamp is invalid")))?;
        if until > now {
            busy = true;
            continue;
        }
        let Some((warm_token, warm_receiver_fence)) =
            super::work::ready_receiver_fence(&candidate, record.payload.id.as_str())
        else {
            reason = "miss_prepared_receiver_fence_unavailable";
            continue;
        };
        if proof_expired {
            reason = "miss_stale_ready_proof";
            stale.get_or_insert_with(|| ReadyProofRequest {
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
    Ok(Candidate::Unavailable(if let Some(expected) = stale {
        ClaimOutcome::NeedsHealth(expected)
    } else if busy {
        ClaimOutcome::Busy
    } else if let Some(expected) = stale {
        ClaimOutcome::NeedsHealth(expected)
    } else {
        ClaimOutcome::Miss(reason)
    }))
}
