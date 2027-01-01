//! Store, resolve and read cleanup debts in the caller's transaction.

use std::collections::BTreeSet;

use bson::{Bson, Document};
use cma_core_store::outbox_debt_state::GuardResolution;
use cma_core_store::outbox_debt_storage::WriterError;
use cma_core_store::outbox_debt_transaction::{self as debt_rows, DebtSession, OriginRows};
use cma_types::{CompensationDebtKind, DerivedOpKey, OutboxStatus};

use super::fields::{
    encode, optional_document, same_identity, status, string, verify_origin_lease,
};
use super::identity::{DebtOriginExt as _, DebtOriginStorageExt as _, GuardStorageExt as _};
use super::pending_authorization::{authorize_pending, HomeDispatchMarks};
use super::row_state::validate_state;
use super::settlement::check_retirement_groups;
use super::stored_identity::RowChecks;
use super::{origin_identity, PendingIntent, CREDENTIAL};
use crate::outbox_custody_rules::custody_write_matched;
use crate::outbox_debt_write_rules::{
    debt_lease_text, debt_parent_read, debt_row_lookup, guard_debt_stands, guard_resolution_write,
    mint_clears_guard, payable_debt_stands, rollback_guard, rollback_slot_released, DebtParentRead,
    GuardResolutionWrite, RollbackGuard,
};
use crate::outbox_pending_authorization_rules::{CREATE_KINDS, RETIRE_KIND};
use crate::outbox_row_state_rules::{debt_target_collision, DebtTargetCollision};
use crate::outbox_shared_values::{
    ExpectedDebtGroups, GuardOutcome, GuardRef, InsertOutcome, Origin, PreparedMintIdentity,
    SettlementGate,
};

/// What the application still owns of a debt write.
#[derive(Clone, Copy)]
pub struct DebtChecks {
    pub rows: RowChecks,
    pub home: HomeDispatchMarks,
}

/// The debts of one transaction: the caller's rows, its session and the checks it still owns.
/// Nothing here opens, commits or repeats a transaction.
pub struct DebtTransaction<'a> {
    pub debts: DebtSession<'a>,
    pub origins: OriginRows<'a>,
    pub checks: DebtChecks,
}

impl DebtTransaction<'_> {
    /// Read the row that owns the debt, with its current lease.
    // formal: blocked — Read the resource and then its Sandbox on the same session through verify_origin_lease and debt_parent_read. | MongoDB driver | The driver call and its session are outside the proof. | outbox_debt_writes::a_child_debt_also_reads_its_open_sandbox
    pub async fn origin_row(&mut self, origin: &Origin) -> Result<Document, WriterError> {
        origin.validate()?;
        let identity = origin_identity(origin);
        let row = self
            .debts
            .read_origin(self.origins, &origin.resource)
            .await?;
        let row = row.ok_or(WriterError::Superseded)?;
        verify_origin_lease(&row, origin)?;
        let (sandbox, owner) = (identity.sandbox, identity.owner);
        match debt_parent_read(identity.kind, row.get_str("sandbox_id").ok(), sandbox) {
            DebtParentRead::Itself => {}
            DebtParentRead::Foreign => return Err(WriterError::Invalid("child parent linkage")),
            // The caller must also write its parent admission fence before the
            // child transition so parent retirement conflicts with publication.
            DebtParentRead::Sandbox => {
                let parent = self.debts.read_open_sandbox(self.origins, sandbox, owner);
                parent.await?.ok_or(WriterError::Superseded)?;
            }
        }
        Ok(row)
    }

    /// Insert a debt once. `known_debt_ids` lists every key that the caller has already seen.
    // formal: blocked — Look for an earlier row through debt_row_lookup, compare it through debt_target_collision and insert on the same session. | MongoDB driver | The driver call and its session are outside the proof. | outbox_debt_writes::a_debt_is_inserted_once
    pub(super) async fn insert(
        &mut self,
        envelope: Document,
        extra: Option<(&str, Document)>,
        initial: OutboxStatus,
        now_ms: i64,
        known_debt_ids: Option<&BTreeSet<String>>,
    ) -> Result<InsertOutcome, WriterError> {
        let key = string(&envelope, "_id")?;
        let stored = if debt_row_lookup(known_debt_ids.map(|ids| ids.contains(key))) {
            self.debts.read(key).await?
        } else {
            None
        };
        let same = stored.as_ref().map(|row| same_identity(row, &envelope));
        match (debt_target_collision(same), &stored) {
            (DebtTargetCollision::Insert, _) => {}
            (DebtTargetCollision::Duplicate, Some(row)) => {
                return Ok(InsertOutcome::Existing(status(row)?));
            }
            _ => return Err(WriterError::DuplicateConflict),
        }
        // A concurrent insert may abort this transaction. Preserve Mongo's
        // original error and let the caller replay under a fresh snapshot.
        let row = debt_rows::new_debt_row(envelope, extra, initial, now_ms);
        self.debts.insert(row).await?;
        Ok(InsertOutcome::Inserted)
    }

    // formal: no decision — Read the guard on the same session and validate it.
    pub async fn read_guard(&mut self, guard: &GuardRef) -> Result<Document, WriterError> {
        let row = self.debts.read(&guard.debt_key).await?;
        let row = row.ok_or(WriterError::Missing)?;
        validate_guard_row(guard, &row)?;
        Ok(row)
    }

    // formal: blocked — Compare the recorded resolution and write the one that outbox_debt_write_rules::guard_resolution_write admits, once, from the request that was read. | MongoDB driver | The driver call and its session are outside the proof. | outbox_debt_writes::a_guard_is_resolved_once
    pub(super) async fn resolve_guard(
        &mut self,
        guard: &GuardRef,
        row: &Document,
        resolution: GuardResolution,
        due_at: Option<i64>,
    ) -> Result<GuardOutcome, WriterError> {
        let current = status(row)?;
        let encoded = encode(&resolution)?;
        let recorded = optional_document(row, "guard_resolution")?.map(|stored| *stored == encoded);
        match guard_resolution_write(recorded, current, due_at) {
            GuardResolutionWrite::Write(target) => {
                let update = debt_rows::guard_resolution_update(target, encoded, due_at);
                let matched = self.debts.write_open_guard(guard.envelope()?, row, update);
                if !custody_write_matched(matched.await?) {
                    return Err(WriterError::Superseded);
                }
                Ok(GuardOutcome::Applied(target))
            }
            GuardResolutionWrite::Kept => Ok(GuardOutcome::Existing(current)),
            GuardResolutionWrite::Superseded => Err(WriterError::Superseded),
        }
    }

    // formal: blocked — Insert a payable debt. An open guard under the same key refuses through outbox_debt_write_rules::payable_debt_stands. | MongoDB driver | The driver call and its session are outside the proof. | outbox_debt_writes::a_payable_debt_never_replaces_an_open_guard
    pub async fn put_pending(
        &mut self,
        origin: &Origin,
        intent: &PendingIntent,
        source_guard: Option<&str>,
        now_ms: i64,
        known_debt_ids: Option<&BTreeSet<String>>,
    ) -> Result<InsertOutcome, WriterError> {
        let envelope = payable_envelope(origin, intent, source_guard)?;
        let pending = OutboxStatus::Pending;
        let outcome = self
            .insert(envelope, None, pending, now_ms, known_debt_ids)
            .await?;
        if !payable_debt_stands(existing_status(&outcome)) {
            return Err(WriterError::DuplicateConflict);
        }
        Ok(outcome)
    }

    /// Open the guard of a mint before its request may be sent.
    // formal: blocked — Check the executing create lease and insert the guard through outbox_debt_write_rules::guard_debt_stands. | MongoDB driver | The driver call and its session are outside the proof. | outbox_debt_writes::a_guard_needs_the_executing_create
    pub async fn put_guard(
        &mut self,
        origin: &Origin,
        mint_key: &DerivedOpKey,
        now_ms: i64,
    ) -> Result<GuardRef, WriterError> {
        let row = self.origin_row(origin).await?;
        require_lease(&row, &["provisioning"], &CREATE_KINDS, "executing")?;
        let guard = GuardRef {
            origin: origin.clone(),
            debt_key: origin.debt_key(CREDENTIAL),
            mint_key: mint_key.clone(),
        };
        let open = OutboxStatus::GuardPending;
        let outcome = self
            .insert(guard.envelope()?, None, open, now_ms, None)
            .await?;
        if !guard_debt_stands(existing_status(&outcome)) {
            return Err(WriterError::Superseded);
        }
        Ok(guard)
    }

    // formal: blocked — Clear the guard only with the recorded request of the completed mint through outbox_debt_write_rules::mint_clears_guard. | MongoDB driver | The driver call and its session are outside the proof. | outbox_debt_writes::only_the_recorded_mint_clears_its_guard
    pub async fn settle_guard(
        &mut self,
        guard: &GuardRef,
        completed: &PreparedMintIdentity,
    ) -> Result<GuardOutcome, WriterError> {
        let parent = self.origin_row(&guard.origin).await?;
        require_lease(&parent, &["active"], &CREATE_KINDS, "executing")?;
        let row = self.read_guard(guard).await?;
        let completed = encode(completed)?;
        let recorded = optional_document(&row, "prepared")?.map(|stored| *stored == completed);
        if !mint_clears_guard(recorded) {
            return Err(WriterError::Superseded);
        }
        let cleared = GuardResolution::GuardClearedOnSuccess;
        self.resolve_guard(guard, &row, cleared, None).await
    }

    // formal: blocked — After the released owner slot, resolve the guard as outbox_debt_write_rules::rollback_guard decides. | MongoDB driver | The driver call and its session are outside the proof. | outbox_debt_writes::a_rollback_starts_only_a_dispatched_guard
    pub async fn activate_guard(
        &mut self,
        guard: &GuardRef,
        now_ms: i64,
    ) -> Result<GuardOutcome, WriterError> {
        let parent = self.origin_row(&guard.origin).await?;
        require_lease(&parent, &["failed"], &CREATE_KINDS, "fencing_rollback")?;
        if !rollback_slot_released(parent.get_bool("owner_slot_released").ok()) {
            return Err(WriterError::Superseded);
        }
        let row = self.read_guard(guard).await?;
        let recorded = optional_document(&row, "prepared")?.is_some();
        let (resolution, due_at) = match rollback_guard(recorded, now_ms) {
            RollbackGuard::Activate { due_at_ms } => {
                (GuardResolution::RollbackActivated, Some(due_at_ms))
            }
            RollbackGuard::NeverDispatched => (
                GuardResolution::DispatchNeverReserved { retirement: None },
                None,
            ),
        };
        self.resolve_guard(guard, &row, resolution, due_at).await
    }

    // formal: no decision — Authorize and store every intent in order on the same session.
    pub async fn upsert_pending(
        &mut self,
        origin: &Origin,
        intents: &[PendingIntent],
        now_ms: i64,
    ) -> Result<Vec<InsertOutcome>, WriterError> {
        let row = self.origin_row(origin).await?;
        let mut outcomes = Vec::with_capacity(intents.len());
        for intent in intents {
            authorize_pending(&row, &origin.resource, intent, self.checks.home)?;
            outcomes.push(self.put_pending(origin, intent, None, now_ms, None).await?);
        }
        Ok(outcomes)
    }

    // formal: no decision — Check the retirement lease, then its sealed groups.
    pub async fn settled_for_fence(
        &mut self,
        retire: &Origin,
        expected: &ExpectedDebtGroups,
    ) -> Result<SettlementGate, WriterError> {
        let parent = self.origin_row(retire).await?;
        require_lease(&parent, &["retiring", "retired"], &RETIRE_KIND, "executing")?;
        let rows = self.checks.rows;
        check_retirement_groups(&mut self.debts, retire, &parent, expected, rows).await
    }
}

// formal: no decision — Encode the immutable part of a payable debt in the stored order.
pub(super) fn payable_envelope(
    origin: &Origin,
    intent: &PendingIntent,
    source_guard: Option<&str>,
) -> Result<Document, WriterError> {
    let (kind, payload) = intent.immutable_payload(origin)?;
    let mut envelope = origin.envelope(kind)?;
    envelope.insert("payload", payload);
    envelope.insert("source_guard", source_guard.map_or(Bson::Null, Bson::from));
    Ok(envelope)
}

// formal: blocked — Compare the stored identity fields with the guard and validate the stored state. | BSON boundary | The stored document is outside the proof. | outbox_debt_writes::a_guard_row_keeps_its_own_identity
pub fn validate_guard_row(guard: &GuardRef, row: &Document) -> Result<(), WriterError> {
    let envelope = guard.envelope()?;
    if !same_identity(row, &envelope) {
        return Err(WriterError::DuplicateConflict);
    }
    validate_state(row, CREDENTIAL, Some(&guard.origin))?;
    Ok(())
}

// formal: core — Read the status, then the operation kind and then the phase. | outbox_debt_write_rules::debt_lease_text
pub fn require_lease(
    row: &Document,
    statuses: &[&str],
    kinds: &[&str],
    phase: &str,
) -> Result<(), WriterError> {
    let lease = row
        .get_document("op_lease")
        .map_err(|_| WriterError::Superseded)?;
    let phases: &[&str] = &[phase];
    for (document, field, allowed) in [
        (row, "status", statuses),
        (lease, "op_kind", kinds),
        (lease, "phase", phases),
    ] {
        if !debt_lease_text(allowed, string(document, field)?) {
            return Err(WriterError::Superseded);
        }
    }
    Ok(())
}

// formal: no decision — Borrow the stored status of a debt that existed before this insert.
pub(super) fn existing_status(outcome: &InsertOutcome) -> Option<OutboxStatus> {
    match outcome {
        InsertOutcome::Inserted => None,
        InsertOutcome::Existing(status) => Some(*status),
    }
}

// formal: no decision — Name the kind of debt that an intent becomes.
pub(super) fn intent_kind(intent: &PendingIntent) -> CompensationDebtKind {
    match intent {
        PendingIntent::CredentialRevoke(_) => CREDENTIAL,
        PendingIntent::ChannelUnbind(_) => CompensationDebtKind::ChannelUnbind,
        PendingIntent::HomeStorageRelease(_)
        | PendingIntent::HomeReservationRelease(_)
        | PendingIntent::HomeReleaseGroup(_) => CompensationDebtKind::HomeStorageRelease,
    }
}
