use super::*;
use crate::erasure::{
    advance_erasure_counters, completion_permitted, live_erasure_fence, next_erasure_retry,
    next_erasure_step, work_due, write_erasure_tombstone, ErasureCompletionTimes,
};
use crate::store_policy::{receipt_audit_sequence_matches, ReceiptAuditIdentity};
use crate::work_policy::{
    account_erasure_can_rearm, account_erasure_fence_admission, account_erasure_status_active,
    append_completed_step, apply_erasure_status_write, claim_inputs_admitted, first_work,
    initial_request_deadline, install_lease, next_claim_fence, release_lease, renew_lease,
    shift_receipt_time, ErasureFenceAdmission, ErasureStatusWrite, LeaseRelease,
};
use crate::{rfc3339_at, seconds_from_rfc3339, SubjectId};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    time::{Duration, UNIX_EPOCH},
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountDeletion {
    pub id: AccountDeletionId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<SubjectId>,
    pub subject_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_subject_hash: Option<String>,
    pub status: AccountDeletionStatus,
    pub step: ErasureStep,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block: Option<ErasureBlock>,
    pub requested_at: String,
    pub deadline_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expire_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverify_at: Option<String>,
    pub work: ErasureWork,
    pub inventory: ErasureInventory,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub residue: Option<ResidueReport>,
    pub revision: u64,
    pub event_seq: u64,
    pub steps: Vec<StepProgress>,
}
impl AccountDeletion {
    // formal: open — Initial work and the seven-day deadline have contracts. The request identity and other initial fields need a record contract.
    pub fn request(
        id: AccountDeletionId,
        subject: SubjectId,
        at: &str,
    ) -> Result<Self, AccountDeletionError> {
        if subject.as_str().trim().is_empty()
            || !cma_documents::document_artifacts::valid_id(id.as_str(), "acd_")
        {
            return Err(AccountDeletionError::Invalid);
        }
        let hash = subject_hash(&subject);
        Ok(Self {
            id,
            subject: Some(subject),
            subject_hash: hash.clone(),
            active_subject_hash: Some(hash),
            status: AccountDeletionStatus::Running,
            step: ErasureStep::Inventory,
            block: None,
            requested_at: at.into(),
            deadline_at: receipt_timestamp(initial_request_deadline(seconds_from_rfc3339(at)))?,
            completed_at: None,
            expire_at: None,
            reverify_at: None,
            work: first_work(at),
            inventory: ErasureInventory::default(),
            residue: None,
            revision: 1,
            event_seq: 1,
            steps: vec![],
        })
    }
    // formal: core — Project the persisted status into the active receipt rule. | work_policy::account_erasure_status_active
    pub fn is_active(&self) -> bool {
        account_erasure_status_active(self.status)
    }
    // formal: core — The time strings supply ordered ready and expiry observations to the work admission rule. | erasure::work_due
    pub fn is_due(&self, now: &str) -> bool {
        work_due(
            self.status == AccountDeletionStatus::Running,
            self.work.ready_at.as_str() <= now,
            self.work
                .lease
                .as_ref()
                .map(|lease| lease.expires_at.as_str() <= now),
        )
    }
    // formal: open — The separate admission, fence and lease field contracts still need a combined record transition.
    pub fn claim(
        &mut self,
        holder: &str,
        now: &str,
        lease: Duration,
    ) -> Result<u64, AccountDeletionError> {
        if !claim_inputs_admitted(
            !holder.trim().is_empty(),
            !lease.is_zero(),
            self.is_due(now),
        ) {
            return Err(AccountDeletionError::Invalid);
        }
        let expires_at = later(now, lease)?;
        if expires_at.as_str() <= now {
            return Err(AccountDeletionError::Invalid);
        }
        let fence = self.work.next_fence;
        let next = next_claim_fence(fence).ok_or(AccountDeletionError::Invalid)?;
        self.bump()?;
        install_lease(
            &mut self.work,
            ErasureLease {
                holder: holder.into(),
                fence,
                token: uuid::Uuid::new_v4().to_string(),
                expires_at,
            },
            next,
        );
        Ok(fence)
    }
    // formal: open — Successor, history and scheduling contracts still need the full record and audit event frame.
    pub fn advance(
        &mut self,
        fence: u64,
        at: &str,
        counts: BTreeMap<String, u64>,
    ) -> Result<ErasureEvent, AccountDeletionError> {
        self.require_fence(fence, at)?;
        let current = ERASURE_ORDER
            .iter()
            .position(|step| *step == self.step)
            .ok_or(AccountDeletionError::Invalid)?;
        let next =
            next_erasure_step(ERASURE_ORDER, current).ok_or(AccountDeletionError::Invalid)?;
        let event = self.event(
            at,
            ErasureEventKind::Completed {
                counts: counts.clone(),
            },
        )?;
        append_completed_step(
            &mut self.steps,
            StepProgress {
                step: self.step,
                completed_at: at.into(),
                counts,
            },
        );
        self.step = next;
        self.schedule(at);
        Ok(event)
    }
    // formal: open — The work update preserves token, holder and fence. The live-fence and receipt revision require a combined transition contract.
    pub fn renew(
        &mut self,
        fence: u64,
        now: &str,
        lease: Duration,
    ) -> Result<(), AccountDeletionError> {
        self.require_fence(fence, now)?;
        if lease.is_zero() {
            return Err(AccountDeletionError::Invalid);
        }
        let expires_at = later(now, lease)?;
        if expires_at.as_str() <= now {
            return Err(AccountDeletionError::Invalid);
        }
        self.revise()?;
        assert!(
            renew_lease(&mut self.work, expires_at),
            "live fence has a lease"
        );
        Ok(())
    }
    /// Release a live lease until `until`. An expired lease cannot defer.
    // formal: open — The work field and counter postconditions are separate from the complete record transition.
    pub fn defer(
        &mut self,
        fence: u64,
        now: &str,
        until: &str,
    ) -> Result<(), AccountDeletionError> {
        self.require_fence(fence, now)?;
        let ready_at = later(until, Duration::ZERO)?;
        self.revise()?;
        release_lease(&mut self.work, LeaseRelease::Defer { until: ready_at });
        Ok(())
    }
    // formal: open — Exact delay, work field updates and counter changes still need the full event and record frame.
    pub fn retry(
        &mut self,
        fence: u64,
        at: &str,
        failure: ErasureFailureCode,
    ) -> Result<ErasureEvent, AccountDeletionError> {
        self.require_fence(fence, at)?;
        let (attempts, delay) =
            next_erasure_retry(self.work.attempts).ok_or(AccountDeletionError::Invalid)?;
        let ready_at = later(at, Duration::from_secs(delay))?;
        let event = self.event(at, ErasureEventKind::Retried { failure })?;
        release_lease(
            &mut self.work,
            LeaseRelease::Retry {
                until: ready_at,
                attempts,
            },
        );
        Ok(event)
    }
    // formal: open — Audit scrub and lease release have individual contracts. The status, reason and event frame still need one transition proof.
    pub fn block(
        &mut self,
        fence: u64,
        at: &str,
        reason: ErasureBlock,
    ) -> Result<ErasureEvent, AccountDeletionError> {
        self.require_fence(fence, at)?;
        let event = self.event(
            at,
            ErasureEventKind::Blocked {
                reason: reason.clone(),
            },
        )?;
        apply_erasure_status_write(
            &mut self.status,
            &mut self.block,
            ErasureStatusWrite::Block(reason),
        );
        release_lease(&mut self.work, LeaseRelease::KeepSchedule);
        Ok(event)
    }
    // formal: open — The exact blocked-to-running event and record frame still need a transition proof.
    pub fn rearm(&mut self, at: &str) -> Result<ErasureEvent, AccountDeletionError> {
        if !account_erasure_can_rearm(self.status) {
            return Err(AccountDeletionError::Invalid);
        }
        later(at, Duration::ZERO)?;
        let event = self.event(at, ErasureEventKind::Rearmed)?;
        apply_erasure_status_write(&mut self.status, &mut self.block, ErasureStatusWrite::Rearm);
        self.schedule(at);
        Ok(event)
    }
    // formal: blocked — SystemTime computes the expiry and recheck observations. erasure::write_erasure_tombstone proves the persisted terminal write and history frame. | completion_scrubs_each_personal_inventory_without_losing_aggregate_counts
    pub fn complete(
        &mut self,
        fence: u64,
        at: &str,
        tombstone_retention: Duration,
    ) -> Result<ErasureEvent, AccountDeletionError> {
        self.require_fence(fence, at)?;
        if !completion_permitted(
            self.step == ErasureStep::VerifyNoResidue,
            self.residue.as_ref().map(ResidueReport::is_zero),
            !tombstone_retention.is_zero(),
        ) {
            return Err(AccountDeletionError::Invalid);
        }
        let expiry = later(at, tombstone_retention)?;
        let reverify_at = later(at, Duration::from_secs(86400))?;
        let event = self.event(
            at,
            ErasureEventKind::Completed {
                counts: BTreeMap::new(),
            },
        )?;
        write_erasure_tombstone(
            ErasureCompletionTimes {
                completed_at: at,
                expire_at: expiry,
                reverify_at,
            },
            &mut self.inventory,
            &mut self.steps,
            StepProgress {
                step: ErasureStep::VerifyNoResidue,
                completed_at: at.into(),
                counts: BTreeMap::new(),
            },
            &mut self.status,
            &mut self.subject,
            &mut self.active_subject_hash,
            &mut self.block,
            &mut self.work.lease,
            &mut self.completed_at,
            &mut self.expire_at,
            &mut self.reverify_at,
        );
        Ok(event)
    }
    // formal: no decision — Copy receipt fields from the current record.
    pub fn receipt(&self) -> Receipt {
        Receipt {
            id: self.id.clone(),
            status: self.status,
            step: self.step,
            requested_at: self.requested_at.clone(),
            deadline_at: self.deadline_at.clone(),
            completed_at: self.completed_at.clone(),
            steps: self.steps.clone(),
        }
    }
    pub fn current_event(&self, at: &str, kind: ErasureEventKind) -> ErasureEvent {
        let kind = match kind {
            ErasureEventKind::Blocked { reason } => ErasureEventKind::Blocked {
                reason: reason.for_audit(),
            },
            other => other,
        };
        ErasureEvent {
            deletion_id: self.id.clone(),
            seq: self.event_seq,
            at: at.into(),
            step: self.step,
            kind,
        }
    }
    // formal: core — Project the event IDs and ordinals using their typed identifiers. | store_policy::receipt_audit_sequence_matches
    pub fn event_sequence_matches(&self, previous: u64, events: &[ErasureEvent]) -> bool {
        let identities: Vec<_> = events
            .iter()
            .map(|event| ReceiptAuditIdentity {
                deletion_id: event.deletion_id.as_str(),
                sequence: event.seq,
            })
            .collect();
        receipt_audit_sequence_matches(self.id.as_str(), previous, self.event_seq, &identities)
    }
    // formal: blocked — The RFC 3339 clock adapter compares the observed lease times. work_policy::account_erasure_fence_admission fixes stale-fence priority. | lease_writes_keep_the_exact_work_fields
    fn require_fence(&self, fence: u64, at: &str) -> Result<(), AccountDeletionError> {
        let live = live_erasure_fence(
            self.status == AccountDeletionStatus::Running,
            self.work
                .lease
                .as_ref()
                .map(|lease| (lease.fence, lease.expires_at.as_str() > at)),
            fence,
        );
        match account_erasure_fence_admission(live, live && later(at, Duration::ZERO).is_ok()) {
            ErasureFenceAdmission::Live => Ok(()),
            ErasureFenceAdmission::InvalidTime => Err(AccountDeletionError::Invalid),
            ErasureFenceAdmission::Stale => Err(AccountDeletionError::StaleFence),
        }
    }
    fn event(
        &mut self,
        at: &str,
        kind: ErasureEventKind,
    ) -> Result<ErasureEvent, AccountDeletionError> {
        self.bump()?;
        Ok(self.current_event(at, kind))
    }
    // formal: core — Map simultaneous counter advancement into the domain error. | erasure::advance_erasure_counters
    fn bump(&mut self) -> Result<(), AccountDeletionError> {
        advance_erasure_counters(&mut self.revision, &mut self.event_seq, true)
            .then_some(())
            .ok_or(AccountDeletionError::Invalid)
    }
    // formal: core — Map revision-only advancement into the domain error. | erasure::advance_erasure_counters
    fn revise(&mut self) -> Result<(), AccountDeletionError> {
        advance_erasure_counters(&mut self.revision, &mut self.event_seq, false)
            .then_some(())
            .ok_or(AccountDeletionError::Invalid)
    }
    // formal: core — Convert the borrowed timestamp and release authority with the reset transition. | work_policy::release_lease
    fn schedule(&mut self, at: &str) {
        release_lease(&mut self.work, LeaseRelease::Reset { at: at.into() });
    }
}
fn later(at: &str, duration: Duration) -> Result<String, AccountDeletionError> {
    receipt_timestamp(shift_receipt_time(
        seconds_from_rfc3339(at),
        duration.as_secs(),
    ))
}

fn receipt_timestamp(seconds: Option<u64>) -> Result<String, AccountDeletionError> {
    let seconds = seconds.ok_or(AccountDeletionError::Invalid)?;
    let instant = UNIX_EPOCH
        .checked_add(Duration::from_secs(seconds))
        .ok_or(AccountDeletionError::Invalid)?;
    Ok(rfc3339_at(instant))
}
