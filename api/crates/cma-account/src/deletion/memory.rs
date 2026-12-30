//! In-memory implementation for deterministic domain and interface fixtures.
use super::*;
use crate::erasure::{admit_erasure_revision, progress_readback_matches, RevisionAdmission};
use crate::store_policy::{
    existing_erasure_receipt, plan_receipt_readback, plan_receipt_readback_evidence,
    plan_receipt_write_evidence, receipt_lease_matches, receipt_lease_time, receipt_lookup_matches,
    receipt_rank, receipt_write_authority, ReceiptLeaseIdentity, ReceiptLeaseTime, ReceiptReadback,
    ReceiptReadbackEvidence, ReceiptWriteEvidence,
};
use crate::SubjectId;
use async_trait::async_trait;
use std::{collections::BTreeMap, sync::Mutex, time::Duration};

#[derive(Default)]
pub struct MemoryAccountDeletionStore(Mutex<State>);
#[derive(Default)]
struct State {
    records: BTreeMap<AccountDeletionId, AccountDeletion>,
    keys: BTreeMap<(String, String), AccountDeletionId>,
    events: BTreeMap<AccountDeletionId, Vec<ErasureEvent>>,
    checkpoints: BTreeMap<AccountDeletionId, (u64, ErasureCheckpoint)>,
    #[cfg(test)]
    commit_now: Option<String>,
}
#[async_trait]
impl AccountDeletionStore for MemoryAccountDeletionStore {
    // formal: blocked — std::sync::Mutex and BTreeMap lookup read by the exact subject digest and replay-key digest. | durable_receipt_rejects_foreign_lease_and_event
    async fn replay(
        &self,
        subject: &SubjectId,
        key: &str,
    ) -> Result<Option<AccountDeletion>, AccountDeletionError> {
        let state = self
            .0
            .lock()
            .map_err(|_| AccountDeletionError::Store("memory authority poisoned".into()))?;
        let identity = (subject_hash(subject), crate::receipts::key_hash(key));
        Ok(state
            .keys
            .get(&identity)
            .and_then(|id| state.records.get(id))
            .cloned())
    }
    // formal: blocked — Mutex and BTreeMap hold the atomic request writes. store_policy::existing_erasure_receipt orders replay and active reuse, and receipt_lookup_matches checks ownership. | durable_receipt_rejects_foreign_lease_and_event
    async fn request(
        &self,
        subject: &SubjectId,
        key: &str,
        at: &str,
    ) -> Result<AccountDeletion, AccountDeletionError> {
        let mut state = self
            .0
            .lock()
            .map_err(|_| AccountDeletionError::Store("memory authority poisoned".into()))?;
        let hash = subject_hash(subject);
        let identity = (hash.clone(), crate::receipts::key_hash(key));
        let replayed = state
            .keys
            .get(&identity)
            .and_then(|id| state.records.get(id));
        let active = if replayed.is_none() {
            state.records.values().find(|record| {
                receipt_lookup_matches(&hash, &record.subject_hash, record.is_active(), true)
            })
        } else {
            None
        };
        if let Some(record) = existing_erasure_receipt(replayed, active) {
            return Ok(record.clone());
        }
        let record = AccountDeletion::request(AccountDeletionId::generate(), subject.clone(), at)?;
        state.keys.insert(identity, record.id.clone());
        state
            .events
            .insert(record.id.clone(), vec![record.started_event(at)]);
        state.records.insert(record.id.clone(), record.clone());
        Ok(record)
    }
    // formal: blocked — Mutex and BTreeMap supply receipt candidates to store_policy::receipt_lookup_matches. | receipt_lookup_prefers_active_then_time_then_id
    async fn active(
        &self,
        subject: &SubjectId,
    ) -> Result<Option<AccountDeletion>, AccountDeletionError> {
        let state = self
            .0
            .lock()
            .map_err(|_| AccountDeletionError::Store("memory authority poisoned".into()))?;
        let owner = subject_hash(subject);
        Ok(state
            .records
            .values()
            .find(|record| {
                receipt_lookup_matches(&owner, &record.subject_hash, record.is_active(), true)
            })
            .cloned())
    }
    // formal: blocked — Mutex and BTreeMap supply receipt candidates to store_policy::receipt_lookup_matches and receipt_rank. | receipt_lookup_prefers_active_then_time_then_id
    async fn latest(
        &self,
        subject: &SubjectId,
    ) -> Result<Option<AccountDeletion>, AccountDeletionError> {
        let state = self
            .0
            .lock()
            .map_err(|_| AccountDeletionError::Store("memory authority poisoned".into()))?;
        let owner = subject_hash(subject);
        Ok(state
            .records
            .values()
            .filter(|record| {
                receipt_lookup_matches(&owner, &record.subject_hash, record.is_active(), false)
            })
            .max_by(|left, right| {
                receipt_rank(left.is_active(), &left.requested_at, left.id.as_str()).cmp(
                    &receipt_rank(right.is_active(), &right.requested_at, right.id.as_str()),
                )
            })
            .cloned())
    }
    // formal: blocked — std::sync::Mutex and BTreeMap read the receipt by the supplied key. | worker_steps_persist_the_observed_whole_second
    async fn get(
        &self,
        id: &AccountDeletionId,
    ) -> Result<Option<AccountDeletion>, AccountDeletionError> {
        Ok(self
            .0
            .lock()
            .map_err(|_| AccountDeletionError::Store("memory authority poisoned".into()))?
            .records
            .get(id)
            .cloned())
    }
    // formal: blocked — Mutex and ordered BTreeMap supply claim candidates. The proved due and claim rules admit the selected work before recording its start. | worker_steps_persist_the_observed_whole_second
    async fn claim_due(
        &self,
        holder: &str,
        now: &str,
        lease: Duration,
    ) -> Result<Option<AccountDeletion>, AccountDeletionError> {
        let mut state = self
            .0
            .lock()
            .map_err(|_| AccountDeletionError::Store("memory authority poisoned".into()))?;
        let Some(record) = state.records.values_mut().find(|record| record.is_due(now)) else {
            return Ok(None);
        };
        record.claim(holder, now, lease)?;
        let record = record.clone();
        state
            .events
            .entry(record.id.clone())
            .or_default()
            .push(record.started_event(now));
        Ok(Some(record))
    }
    // formal: blocked — Mutex and BTreeMap apply the receipt, audit and checkpoint writes. The proved revision, lease, audit sequence and evidence rules admit the update. | durable_receipt_rejects_foreign_lease_and_event
    async fn commit(
        &self,
        deletion: AccountDeletion,
        events: Vec<ErasureEvent>,
        expected_revision: u64,
        expected_lease_token: Option<&str>,
        checkpoint: Option<ErasureCheckpoint>,
    ) -> Result<(), AccountDeletionError> {
        let mut state = self
            .0
            .lock()
            .map_err(|_| AccountDeletionError::Store("memory authority poisoned".into()))?;
        let old = state
            .records
            .get(&deletion.id)
            .ok_or(AccountDeletionError::NotFound)?;
        match admit_erasure_revision(
            old.revision,
            expected_revision,
            deletion.revision,
            old.work.next_fence,
            deletion.work.next_fence,
            None,
        ) {
            RevisionAdmission::Allowed => {}
            RevisionAdmission::Conflict => return Err(AccountDeletionError::Conflict),
            RevisionAdmission::Invalid => return Err(AccountDeletionError::Invalid),
        }
        if !receipt_write_authority(
            false,
            old.work.lease.as_ref().map(|lease| lease.token.as_str()),
            expected_lease_token,
        ) {
            return Err(AccountDeletionError::StaleFence);
        }
        if let Some(lease) = &old.work.lease {
            let observe_time = crate::now_rfc3339;
            #[cfg(test)]
            let observe_time = || state.commit_now.clone().unwrap_or_else(observe_time);
            let now = observe_time();
            let before_expiry = crate::seconds_from_rfc3339(&now).and_then(|observed| {
                crate::seconds_from_rfc3339(&lease.expires_at).map(|expiry| observed < expiry)
            });
            match receipt_lease_time(old.status == AccountDeletionStatus::Running, before_expiry) {
                ReceiptLeaseTime::Live => {}
                ReceiptLeaseTime::Stale => return Err(AccountDeletionError::StaleFence),
                ReceiptLeaseTime::Malformed => return Err(AccountDeletionError::Invalid),
            }
        }
        if let Some(lease) = &deletion.work.lease {
            if !receipt_lease_matches(
                expected_lease_token,
                old.work.lease.as_ref().map(|old| old.fence),
                Some(ReceiptLeaseIdentity {
                    token: &lease.token,
                    fence: lease.fence,
                }),
            ) {
                return Err(AccountDeletionError::StaleFence);
            }
            crate::seconds_from_rfc3339(&lease.expires_at).ok_or(AccountDeletionError::Invalid)?;
        }
        if !deletion.event_sequence_matches(old.event_seq, &events) {
            return Err(AccountDeletionError::Invalid);
        }
        match plan_receipt_write_evidence(
            deletion.status == AccountDeletionStatus::Completed,
            checkpoint.as_ref(),
            deletion.completed_at.as_deref(),
        ) {
            ReceiptWriteEvidence::ValidateCompletion {
                checkpoint,
                committed_at,
            } => {
                checkpoint.validate_completion(deletion.id.as_str(), committed_at)?;
            }
            ReceiptWriteEvidence::InvalidCompletion => return Err(AccountDeletionError::Invalid),
            ReceiptWriteEvidence::NoCheckpoint | ReceiptWriteEvidence::SaveProgress(_) => {}
        }
        state
            .events
            .entry(deletion.id.clone())
            .or_default()
            .extend(events);
        if let Some(checkpoint) = checkpoint {
            state
                .checkpoints
                .insert(deletion.id.clone(), (deletion.revision, checkpoint));
        }
        state.records.insert(deletion.id.clone(), deletion);
        Ok(())
    }

    // formal: blocked — Mutex and BTreeMap read the receipt and checkpoint. The readback plan and payload/revision equality use proved rules. | worker_refusal_keeps_its_inventory_and_checkpoint
    async fn committed(
        &self,
        intended: &AccountDeletion,
        checkpoint: Option<&ErasureCheckpoint>,
    ) -> Result<bool, AccountDeletionError> {
        let state = self
            .0
            .lock()
            .map_err(|_| AccountDeletionError::Store("memory authority poisoned".into()))?;
        let evidence = plan_receipt_readback_evidence(
            intended.status == AccountDeletionStatus::Completed,
            checkpoint,
            intended.completed_at.as_deref(),
        );
        let checkpoint = match evidence {
            ReceiptReadbackEvidence::Ordinary(checkpoint) => checkpoint,
            ReceiptReadbackEvidence::MissingCheckpoint
            | ReceiptReadbackEvidence::MissingCompletionTime(_) => {
                return Err(AccountDeletionError::Invalid);
            }
            ReceiptReadbackEvidence::Completed {
                checkpoint: expected,
                committed_at,
            } => {
                expected.validate_completion(intended.id.as_str(), committed_at)?;
                let ReceiptReadback::ReadProgress(expected) = plan_receipt_readback(
                    state.records.get(&intended.id) == Some(intended),
                    Some(expected),
                ) else {
                    return Ok(false);
                };
                let Some((revision, saved)) = state.checkpoints.get(&intended.id) else {
                    return Ok(false);
                };
                saved.validate_completion(intended.id.as_str(), committed_at)?;
                return Ok(progress_readback_matches(
                    intended.revision,
                    *revision,
                    &expected.0,
                    &saved.0,
                ));
            }
        };
        match plan_receipt_readback(
            state.records.get(&intended.id) == Some(intended),
            checkpoint,
        ) {
            ReceiptReadback::Different => Ok(false),
            ReceiptReadback::ExactWithoutProgress => Ok(true),
            ReceiptReadback::ReadProgress(checkpoint) => Ok(state
                .checkpoints
                .get(&intended.id)
                .is_some_and(|(revision, saved)| {
                    progress_readback_matches(intended.revision, *revision, &checkpoint.0, &saved.0)
                })),
        }
    }
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;
