use super::*;
use crate::erasure::{
    advance_erasure_counters, completion_permitted, live_erasure_fence, next_erasure_retry,
    work_due, write_erasure_tombstone, ErasureCompletionTimes,
};
use crate::store_policy::{receipt_audit_sequence_matches, ReceiptAuditIdentity};
use crate::work_policy::{
    account_erasure_can_rearm, account_erasure_fence_admission, account_erasure_status_active,
    advance_erasure_work, apply_silent_erasure_change, change_erasure_status,
    claim_inputs_admitted, completion_deadlines, erasure_request_identity, erasure_started_audit,
    initial_erasure_state, initial_request_deadline, install_lease, new_receipt_identity_allowed,
    reserve_erasure_claim, retry_erasure_work, shift_receipt_time, ErasureFenceAdmission,
    ErasureStatusChange, SilentErasureChange, WorkAudit,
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
    // formal: blocked — Unicode trim, the subject digest library and the SystemTime formatter supply constructor inputs. work_policy proves identity admission, initial state and the seven-day deadline. | lease_writes_keep_the_exact_work_fields
    pub fn request(
        id: AccountDeletionId,
        subject: SubjectId,
        at: &str,
    ) -> Result<Self, AccountDeletionError> {
        if !new_receipt_identity_allowed(
            !subject.as_str().trim().is_empty(),
            cma_documents::document_artifacts::valid_id(id.as_str(), "acd_"),
        ) {
            return Err(AccountDeletionError::Invalid);
        }
        let hash = subject_hash(&subject);
        let initial = initial_erasure_state(at);
        let identity = erasure_request_identity(id, subject, hash);
        Ok(Self {
            id: identity.id,
            subject: identity.subject,
            subject_hash: identity.subject_hash,
            active_subject_hash: identity.active_subject_hash,
            status: initial.status,
            step: initial.step,
            block: None,
            requested_at: at.into(),
            deadline_at: receipt_timestamp(initial_request_deadline(seconds_from_rfc3339(at)))?,
            completed_at: None,
            expire_at: None,
            reverify_at: None,
            work: initial.work,
            inventory: ErasureInventory::default(),
            residue: None,
            revision: initial.revision,
            event_seq: initial.event_seq,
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
    // formal: blocked — SystemTime formats expiry and UUID supplies the lease token. work_policy proves claim admission, fence reservation and installation. | lease_writes_keep_the_exact_work_fields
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
        let claim = reserve_erasure_claim(
            self.work.next_fence,
            self.revision,
            self.event_seq,
            expires_at.as_str() > now,
        )
        .ok_or(AccountDeletionError::Invalid)?;
        self.revision = claim.revision;
        self.event_seq = claim.sequence;
        install_lease(
            &mut self.work,
            ErasureLease {
                holder: holder.into(),
                fence: claim.fence,
                token: uuid::Uuid::new_v4().to_string(),
                expires_at,
            },
            claim.next_fence,
        );
        Ok(claim.fence)
    }
    // formal: blocked — The clock adapter and BTreeMap::clone supply the time and existing counts. work_policy::advance_erasure_work ties the successor, history, lease and audit to one transition. | only_the_immediate_successor_can_advance
    pub fn advance(
        &mut self,
        fence: u64,
        at: &str,
        counts: BTreeMap<String, u64>,
    ) -> Result<ErasureEvent, AccountDeletionError> {
        self.require_fence(fence, at)?;
        let audit = advance_erasure_work(
            &mut self.step,
            &mut self.work,
            &mut self.revision,
            &mut self.event_seq,
            &mut self.steps,
            at,
            counts.clone(),
            counts,
        )
        .ok_or(AccountDeletionError::Invalid)?;
        Ok(self.work_event(at, audit))
    }
    // formal: blocked — SystemTime formats the new expiry. work_policy::apply_silent_erasure_change preserves holder, token, fence and audit sequence. | lease_writes_keep_the_exact_work_fields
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
        let expiry_is_later = expires_at.as_str() > now;
        self.change_lease(SilentErasureChange::Renew {
            expires_at,
            expiry_is_later,
        })
    }
    /// Release a live lease until `until`. An expired lease cannot defer.
    // formal: blocked — SystemTime formats the supplied deferral. work_policy::apply_silent_erasure_change preserves attempts and the audit sequence. | lease_writes_keep_the_exact_work_fields
    pub fn defer(
        &mut self,
        fence: u64,
        now: &str,
        until: &str,
    ) -> Result<(), AccountDeletionError> {
        self.require_fence(fence, now)?;
        let ready_at = later(until, Duration::ZERO)?;
        self.change_lease(SilentErasureChange::Defer { until: ready_at })
    }
    // formal: blocked — SystemTime formats the scheduled retry. work_policy::retry_erasure_work retains the current step and applies the retry and audit frame. | deletion_counters_and_retry_keep_exact_boundaries
    pub fn retry(
        &mut self,
        fence: u64,
        at: &str,
        failure: ErasureFailureCode,
    ) -> Result<ErasureEvent, AccountDeletionError> {
        self.require_fence(fence, at)?;
        let (_, delay) =
            next_erasure_retry(self.work.attempts).ok_or(AccountDeletionError::Invalid)?;
        let ready_at = later(at, Duration::from_secs(delay))?;
        let audit = retry_erasure_work(
            &mut self.work,
            &mut self.revision,
            &mut self.event_seq,
            self.step,
            ready_at,
            failure,
        )
        .ok_or(AccountDeletionError::Invalid)?;
        Ok(self.work_event(at, audit))
    }
    // formal: blocked — The clock adapter supplies the observation and SHA-256 supplies the audit digest. work_policy::change_erasure_status keeps the private reason, writes the scrubbed audit and releases the lease. | worker_refusal_keeps_its_inventory_and_checkpoint
    pub fn block(
        &mut self,
        fence: u64,
        at: &str,
        reason: ErasureBlock,
    ) -> Result<ErasureEvent, AccountDeletionError> {
        self.require_fence(fence, at)?;
        let audit_reason = reason.clone().for_audit();
        self.change_status(
            at,
            ErasureStatusChange::Block {
                reason,
                audit_reason,
            },
        )
    }
    // formal: blocked — SystemTime validates the supplied timestamp. work_policy::change_erasure_status clears the block, resets work and produces the exact audit event. | lease_writes_keep_the_exact_work_fields
    pub fn rearm(&mut self, at: &str) -> Result<ErasureEvent, AccountDeletionError> {
        if !account_erasure_can_rearm(self.status) {
            return Err(AccountDeletionError::Invalid);
        }
        later(at, Duration::ZERO)?;
        self.change_status(at, ErasureStatusChange::Rearm { at: at.into() })
    }
    // formal: blocked — SystemTime formats the two bounds from work_policy::completion_deadlines. erasure::write_erasure_tombstone proves the persisted terminal write and history frame. | completion_scrubs_each_personal_inventory_without_losing_aggregate_counts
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
        let deadlines = completion_deadlines(
            seconds_from_rfc3339(at).ok_or(AccountDeletionError::Invalid)?,
            tombstone_retention.as_secs(),
        )
        .ok_or(AccountDeletionError::Invalid)?;
        let expiry = receipt_timestamp(Some(deadlines.expires_at))?;
        let reverify_at = receipt_timestamp(Some(deadlines.reverify_at))?;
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
    // formal: core — Carry the current step and audit sequence into the proved Started event. | work_policy::erasure_started_audit
    pub fn started_event(&self, at: &str) -> ErasureEvent {
        self.work_event(at, erasure_started_audit(self.step, self.event_seq))
    }

    // formal: blocked — SHA-256 formats the selected Sandbox digest and BTreeMap is carried in the supplied event kind. The audit policy proves selection and rewrite of the three Sandbox reasons. | deletion_audit_removes_exactly_the_three_sandbox_ids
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
    // formal: core — Reserve the next audit sequence before building the event. | erasure::advance_erasure_counters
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
    // formal: core — Apply the proved lease-only frame and map refusal to the domain error. | work_policy::apply_silent_erasure_change
    fn change_lease(&mut self, change: SilentErasureChange) -> Result<(), AccountDeletionError> {
        apply_silent_erasure_change(
            &mut self.work,
            &mut self.revision,
            &mut self.event_seq,
            change,
        )
        .then_some(())
        .ok_or(AccountDeletionError::Invalid)
    }
    // formal: core — Use the status frame to supply the exact event and update only the borrowed fields. | work_policy::change_erasure_status
    fn change_status(
        &mut self,
        at: &str,
        change: ErasureStatusChange,
    ) -> Result<ErasureEvent, AccountDeletionError> {
        let audit = change_erasure_status(
            &mut self.status,
            &mut self.block,
            &mut self.work,
            &mut self.revision,
            &mut self.event_seq,
            self.step,
            change,
        )
        .ok_or(AccountDeletionError::Invalid)?;
        Ok(self.work_event(at, audit))
    }
    // formal: no decision — Copy the receipt ID and time and carry the selected audit unchanged.
    fn work_event(&self, at: &str, audit: WorkAudit<BTreeMap<String, u64>>) -> ErasureEvent {
        ErasureEvent {
            deletion_id: self.id.clone(),
            seq: audit.sequence,
            at: at.into(),
            step: audit.step,
            kind: audit.kind,
        }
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
