use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use super::*;

type ClaimKey = (String, String, String);

#[derive(Clone, Default)]
pub(super) struct MemoryLedger {
    rows: Arc<Mutex<HashMap<ClaimKey, LedgerRow>>>,
}

fn key(claim: &OperationClaim) -> ClaimKey {
    (
        claim.subject().as_str().to_owned(),
        claim.operation().to_owned(),
        claim.key().to_owned(),
    )
}

fn deadline_matches(
    row: &LedgerRow,
    claim: &OperationClaim,
    deadline: Deadline,
    comparison_time: SystemTime,
) -> bool {
    let comparison_time = DateTime::from_system_time(comparison_time).to_system_time();
    match deadline {
        Deadline::Lease => {
            row.outcome.is_none()
                && !row.recovery_required
                && &row.fingerprint == claim.fingerprint()
                && row.lease_deadline <= comparison_time
        }
        Deadline::Outcome => {
            row.outcome.is_some()
                && row
                    .outcome_deadline
                    .is_some_and(|expires| expires <= comparison_time)
        }
    }
}

#[async_trait::async_trait]
impl OperationStore for MemoryLedger {
    async fn reserve(&self, claim: &OperationClaim) -> Result<OperationReservation, StoreError> {
        self.reserve_detailed(claim).await.map(|(result, _)| result)
    }

    async fn reserve_detailed(
        &self,
        claim: &OperationClaim,
    ) -> Result<(OperationReservation, bool), StoreError> {
        use OperationReservation::{
            Acquired, Complete, FingerprintMismatch, Pending, RecoveryRequired,
        };

        let now = SystemTime::now();
        let key = key(claim);
        let mut rows = self.rows.lock().unwrap();
        let replace = rows
            .get(&key)
            .is_some_and(|row| deadline_matches(row, claim, Deadline::Outcome, now));
        if replace {
            rows.remove(&key);
        }
        if let Some(row) = rows.get_mut(&key) {
            let result = if &row.fingerprint != claim.fingerprint() {
                FingerprintMismatch
            } else if let Some(outcome) = &row.outcome {
                Complete(outcome.clone())
            } else if row.recovery_required || deadline_matches(row, claim, Deadline::Lease, now) {
                row.recovery_required = true;
                RecoveryRequired
            } else {
                Pending
            };
            return Ok((result, false));
        }
        rows.insert(
            key,
            LedgerRow {
                claim_id: claim.claim_id().to_owned(),
                fingerprint: *claim.fingerprint(),
                lease_deadline: DateTime::from_system_time(claim.lease_expires_at())
                    .to_system_time(),
                recovery_required: false,
                outcome: None,
                outcome_deadline: None,
            },
        );
        Ok((Acquired, replace))
    }

    async fn complete(&self, claim: &OperationClaim, outcome: Vec<u8>) -> Result<(), StoreError> {
        let expires_at = SystemTime::now()
            .checked_add(claim.outcome_retention())
            .ok_or_else(|| {
                StoreError::Malformed("operation outcome retention overflowed".into())
            })?;
        let mut rows = self.rows.lock().unwrap();
        let row = rows.get_mut(&key(claim)).ok_or_else(|| {
            StoreError::Malformed("operation claim disappeared before completion".into())
        })?;
        if row.claim_id != claim.claim_id() {
            return Err(StoreError::Malformed(
                "operation claim was replaced before completion".into(),
            ));
        }
        if &row.fingerprint != claim.fingerprint() {
            return Err(StoreError::Malformed(
                "operation claim fingerprint changed before completion".into(),
            ));
        }
        if let Some(current) = &row.outcome {
            return if current == &outcome {
                Ok(())
            } else {
                Err(StoreError::Malformed(
                    "operation claim already holds a different outcome".into(),
                ))
            };
        }
        row.outcome_deadline = Some(DateTime::from_system_time(expires_at).to_system_time());
        row.outcome = Some(outcome);
        row.recovery_required = false;
        Ok(())
    }
}

#[async_trait::async_trait]
impl AgreementLedger for MemoryLedger {
    async fn row(&self, claim: &OperationClaim) -> Option<LedgerRow> {
        self.rows.lock().unwrap().get(&key(claim)).cloned()
    }

    async fn deadline_matches(
        &self,
        claim: &OperationClaim,
        deadline: Deadline,
        comparison_time: SystemTime,
    ) -> bool {
        self.rows
            .lock()
            .unwrap()
            .get(&key(claim))
            .is_some_and(|row| deadline_matches(row, claim, deadline, comparison_time))
    }
}
