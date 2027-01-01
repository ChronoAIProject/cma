//! Store the credential debts of a retirement together with the authority that they were sealed for.

use std::borrow::Cow;
use std::collections::BTreeSet;

use bson::Document;
use cma_core_store::outbox_debt_storage::{RetireDebtPlanContext, WriterError};
use cma_core_store::outbox_debt_transaction::new_debt_row;
use cma_types::OutboxStatus;

use super::credential_seal::{
    decode_sealed_credential_authority, validate_sealed_credential_authority,
};
use super::debt_transaction::{
    existing_status, intent_kind, payable_envelope, require_lease, DebtTransaction,
};
use super::fields::{encode, verify_origin_lease};
use super::identity::{DebtOriginExt as _, DebtOriginStorageExt as _};
use super::pending_authorization::authorize_pending;
use super::row_state::decode_payload;
use super::stored_identity::RowChecks;
use super::{origin_identity, DebtPayload, PendingIntent, CREDENTIAL};
use crate::outbox_candidate::CREDENTIAL_ISSUANCE_AUTHORITY;
use crate::outbox_custody_rules::custody_write_matched;
use crate::outbox_debt_claim::SealedCredentialAuthority;
use crate::outbox_debt_write_rules::{
    credential_seal_write, debt_batch, debt_batch_together, payable_debt_stands, CredentialSealWrite,
    DebtBatch,
};
use crate::outbox_pending_authorization_rules::RETIRE_KIND;
use crate::outbox_retire_plan_rules::{
    retirement_guard_lineage, retirement_key_conflict, retirement_parent_scope,
    retirement_seal_selection, RetirementParentScope,
};
use crate::outbox_shared_values::{
    CredentialTarget, GuardRef, InsertOutcome, Origin, RetireCredentialGroup,
};

// formal: no decision — Name the one refusal of a damaged authority.
fn invalid() -> WriterError {
    WriterError::Invalid("sealed credential issuance authority")
}

/// The authority of these credentials, checked against the owner, the Sandbox and the targets.
// formal: no decision — Validate the targets, build their authority and check it.
fn sealed_authority(
    origin: &Origin,
    intent: &PendingIntent,
    build: impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority,
    checks: RowChecks,
) -> Result<SealedCredentialAuthority, WriterError> {
    let PendingIntent::CredentialRevoke(targets) = intent.clone().validated(origin)? else {
        return Err(invalid());
    };
    checked_authority(origin, &targets, build, checks)
}

// formal: no decision — Build the authority of these targets and check it before it is stored.
fn checked_authority(
    origin: &Origin,
    targets: &[CredentialTarget],
    build: impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority,
    checks: RowChecks,
) -> Result<SealedCredentialAuthority, WriterError> {
    let authority = build(targets.to_vec());
    let (owner, sandbox) = (&origin.owner_id, &origin.sandbox_id);
    validate_sealed_credential_authority(&authority, owner, sandbox, targets, checks.mint_name)?;
    Ok(authority)
}

/// A complete new payable row. Credentials carry the authority when a seal is given.
// formal: no decision — Encode the envelope, the optional authority and the initial state in the stored order.
pub(super) fn pending_row(
    origin: &Origin,
    intent: &PendingIntent,
    source_guard: Option<&str>,
    now_ms: i64,
    seal: Option<impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority>,
    checks: RowChecks,
) -> Result<Document, WriterError> {
    let authority = seal
        .map(|build| sealed_authority(origin, intent, build, checks))
        .transpose()?;
    let envelope = payable_envelope(origin, intent, source_guard)?;
    let extra = authority.as_ref().map(encode).transpose()?;
    let extra = extra.map(|authority| (CREDENTIAL_ISSUANCE_AUTHORITY, authority));
    Ok(new_debt_row(envelope, extra, OutboxStatus::Pending, now_ms))
}

impl DebtTransaction<'_> {
    /// The Sandbox of a retirement, from the caller's transaction when it was already read there.
    // formal: blocked — Check a Sandbox that was read before through retirement_parent_scope and verify_origin_lease. Otherwise read it. | MongoDB driver | The driver call and its session are outside the proof. | outbox_sealed_debts::a_sandbox_that_was_read_before_is_checked_again
    async fn sandbox_row<'a>(
        &mut self,
        origin: &Origin,
        prefetched: Option<&'a Document>,
    ) -> Result<Cow<'a, Document>, WriterError> {
        let Some(row) = prefetched else {
            return Ok(Cow::Owned(self.origin_row(origin).await?));
        };
        origin.validate()?;
        match retirement_parent_scope(origin_identity(origin), row.get_str("_id").ok()) {
            RetirementParentScope::InvalidResource => {
                return Err(WriterError::Invalid("sandbox aggregate origin"));
            }
            RetirementParentScope::Superseded => return Err(WriterError::Superseded),
            RetirementParentScope::Current => {}
        }
        verify_origin_lease(row, origin)?;
        Ok(Cow::Borrowed(row))
    }

    // formal: blocked — Insert the sealed debt. An open guard refuses through outbox_debt_write_rules::payable_debt_stands, and an earlier row must carry the same authority. | MongoDB driver | The driver call and its session are outside the proof. | outbox_sealed_debts::an_earlier_debt_keeps_its_own_authority
    async fn put_sealed(
        &mut self,
        origin: &Origin,
        intent: &PendingIntent,
        source_guard: Option<&str>,
        now_ms: i64,
        known_debt_ids: Option<&BTreeSet<String>>,
        build: impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority,
    ) -> Result<InsertOutcome, WriterError> {
        let authority = sealed_authority(origin, intent, build, self.checks.rows)?;
        let envelope = payable_envelope(origin, intent, source_guard)?;
        let extra = Some((CREDENTIAL_ISSUANCE_AUTHORITY, encode(&authority)?));
        let pending = OutboxStatus::Pending;
        let outcome = self
            .insert(envelope, extra, pending, now_ms, known_debt_ids)
            .await?;
        let existing = existing_status(&outcome);
        if !payable_debt_stands(existing) {
            return Err(WriterError::DuplicateConflict);
        }
        if existing.is_some() {
            self.seal_credential(origin, |_| authority).await?;
        }
        Ok(outcome)
    }

    // formal: no decision — Store the targets of a handover, with their authority when a seal is given.
    pub(super) async fn put_credential(
        &mut self,
        origin: &Origin,
        targets: Vec<CredentialTarget>,
        source_guard: Option<&str>,
        now_ms: i64,
        known_debt_ids: Option<&BTreeSet<String>>,
        seal: Option<impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority>,
    ) -> Result<InsertOutcome, WriterError> {
        let intent = PendingIntent::CredentialRevoke(targets);
        match seal {
            Some(build) => {
                self.put_sealed(origin, &intent, source_guard, now_ms, known_debt_ids, build)
                    .await
            }
            None => {
                self.put_pending(origin, &intent, source_guard, now_ms, known_debt_ids)
                    .await
            }
        }
    }

    /// Hand the guard of a mint to the retirement that won. Rows that the caller has read in this
    /// transaction are used again, and a new credential debt is sealed in its own insert.
    // formal: blocked — Check the retirement lease and the guard's lineage through outbox_retire_plan_rules::retirement_guard_lineage before the handover. | MongoDB driver | The driver call and its session are outside the proof. | outbox_debt_handover::only_the_released_sandbox_of_the_guard_is_handed_over
    pub async fn transfer_mint_guard(
        &mut self,
        guard: &GuardRef,
        winner: &Origin,
        targets: &[CredentialTarget],
        now_ms: i64,
        context: RetireDebtPlanContext<'_>,
        seal: Option<impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority>,
    ) -> Result<RetireCredentialGroup, WriterError> {
        let parent = self.sandbox_row(winner, context.parent).await?;
        require_lease(&parent, &["retiring"], &RETIRE_KIND, "executing")?;
        let source = &guard.origin;
        if !retirement_guard_lineage(
            origin_identity(source),
            origin_identity(winner),
            source.write_fence,
            winner.op_fence,
            parent.get_bool("owner_slot_released").ok(),
        ) {
            return Err(WriterError::Invalid("retiring guard lineage"));
        }
        self.transfer(guard, winner, &parent, targets, now_ms, context, seal)
            .await
    }

    /// Store the debts of a retirement. New credential debts carry their authority in the same
    /// insert, so no row is read back and written again.
    // formal: blocked — A bulk candidate checks its keys before outbox_debt_write_rules::debt_batch_together chooses the insert. The first credential intent takes the seal through retirement_seal_selection. | MongoDB driver | The driver call and its session are outside the proof. | outbox_sealed_debts::several_new_debts_are_one_insert
    pub async fn upsert_sealed(
        &mut self,
        origin: &Origin,
        intents: &[PendingIntent],
        now_ms: i64,
        context: RetireDebtPlanContext<'_>,
        mut seal: Option<impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority>,
    ) -> Result<Vec<InsertOutcome>, WriterError> {
        let known = context.known_debt_ids;
        let batch = debt_batch(intents.len(), seal.is_some(), known.is_some());
        if matches!(batch, DebtBatch::Empty) {
            return Ok(Vec::new());
        }
        let row = self.sandbox_row(origin, context.parent).await?;
        let mut outcomes = Vec::with_capacity(intents.len());
        let conflicts = match batch {
            DebtBatch::Together => self.check_keys(&row, origin, intents, known)?,
            DebtBatch::Empty | DebtBatch::EachAlone => Vec::new(),
        };
        if debt_batch_together(batch, intents.len(), &conflicts) {
            let mut rows = Vec::with_capacity(intents.len());
            for intent in intents {
                let (selected, remaining) = retirement_seal_selection(intent_kind(intent), seal);
                seal = remaining;
                let checks = self.checks.rows;
                rows.push(pending_row(origin, intent, None, now_ms, selected, checks)?);
                outcomes.push(InsertOutcome::Inserted);
            }
            self.debts.insert_all(rows).await?;
        } else {
            for intent in intents {
                authorize_pending(&row, &origin.resource, intent, self.checks.home)?;
                let (selected, remaining) = retirement_seal_selection(intent_kind(intent), seal);
                seal = remaining;
                outcomes.push(match selected {
                    Some(build) => {
                        self.put_sealed(origin, intent, None, now_ms, known, build)
                            .await?
                    }
                    None => {
                        self.put_pending(origin, intent, None, now_ms, known)
                            .await?
                    }
                });
            }
        }
        if let Some(build) = seal {
            self.seal_credential(origin, build).await?;
        }
        Ok(outcomes)
    }

    /// Check each authorized key in order, including the first one that prevents a bulk insert.
    // formal: core — Authorize each intent, then compare its key. The first known or repeated key ends the search. | outbox_retire_plan_rules::retirement_key_conflict
    fn check_keys(
        &self,
        row: &Document,
        origin: &Origin,
        intents: &[PendingIntent],
        known_debt_ids: Option<&BTreeSet<String>>,
    ) -> Result<Vec<bool>, WriterError> {
        let mut seen = BTreeSet::new();
        let mut conflicts = Vec::new();
        for intent in intents {
            authorize_pending(row, &origin.resource, intent, self.checks.home)?;
            let key = origin.debt_key(intent_kind(intent));
            let known = known_debt_ids.is_some_and(|ids| ids.contains(&key));
            let conflict = retirement_key_conflict(known, seen.contains(&key));
            conflicts.push(conflict);
            if conflict {
                break;
            }
            seen.insert(key);
        }
        Ok(conflicts)
    }

    /// Seal the credential row of a retirement in the same transaction that wrote it. A row that
    /// was handed over keeps its own identity.
    // formal: blocked — Read the exact row and write its authority once through outbox_debt_write_rules::credential_seal_write. | MongoDB driver | The driver call and its session are outside the proof. | outbox_sealed_debts::an_earlier_debt_keeps_its_own_authority
    pub async fn seal_credential(
        &mut self,
        origin: &Origin,
        build: impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority,
    ) -> Result<(), WriterError> {
        let checks = self.checks.rows;
        let envelope = origin.envelope(CREDENTIAL)?;
        let row = self.debts.read_seal_row(envelope.clone()).await?;
        let row = row.ok_or(WriterError::Missing)?;
        let DebtPayload::Credentials(targets) = decode_payload(&row, CREDENTIAL, Some(origin))?
        else {
            return Err(invalid());
        };
        let authority = checked_authority(origin, &targets, build, checks)?;
        let stored = decode_sealed_credential_authority(&row, checks)?;
        match credential_seal_write(stored.map(|stored| stored == authority)) {
            CredentialSealWrite::Kept => return Ok(()),
            CredentialSealWrite::Conflict => return Err(WriterError::DuplicateConflict),
            CredentialSealWrite::Write => {}
        }
        let matched = self.debts.write_seal(envelope, encode(&authority)?).await?;
        if !custody_write_matched(matched) {
            return Err(WriterError::Superseded);
        }
        Ok(())
    }
}
