use super::retire_plan::origin_identity;
use super::*;
use cma_core_store::outbox_debt_transaction as debt_rows;
use cma_sandbox_ops::outbox_custody_rules::custody_write_matched;
use cma_sandbox_ops::outbox_debt_write_rules::{
    debt_lease_text, debt_parent_read, debt_row_lookup, dispatch_time_left, guard_debt_stands,
    guard_resolution_write, mint_clears_guard, mint_dispatch, payable_debt_stands, rollback_guard,
    rollback_slot_released, DebtParentRead, GuardResolutionWrite, MintDispatch, RollbackGuard,
};
use cma_sandbox_ops::outbox_payable_mint_rules::{
    payable_reference_origin, ReferenceOrigin, ReferenceResource,
};
use cma_sandbox_ops::outbox_pending_authorization_rules as pending_rules;
use cma_sandbox_ops::outbox_row_state_rules::{debt_target_collision, DebtTargetCollision};

#[path = "writer/pending_auth_port.rs"]
mod pending_auth;

// formal: blocked — Convert the existing guarded Mongo driver error and preserve its original payload or the invalid fence reason. | store::outbox_debts::claim_metadata_tests::guarded_write_error_preserves_driver_payload
pub(super) fn guarded_write_error(error: GuardedWriteError) -> WriterError {
    match error {
        GuardedWriteError::Mongo(error) => WriterError::Mongo(error),
        GuardedWriteError::Invalid(_) => WriterError::Invalid("lifecycle fence"),
    }
}

impl PendingIntent {
    // formal: blocked — Encode the validated targets under the stored field names of their kind. | BSON boundary | The stored document is outside the proof. | outbox::debt_store_mongo_tests::outbox_writer_pins_ws0_wire_key_and_shard_vectors
    pub(super) fn immutable_payload(
        &self,
        origin: &Origin,
    ) -> Result<(CompensationDebtKind, Document), WriterError> {
        let (kind, targets) = match self.clone().validated(origin)? {
            Self::CredentialRevoke(targets) => {
                (CREDENTIAL, mongodb::bson::serialize_to_bson(&targets))
            }
            Self::ChannelUnbind(targets) => (
                CompensationDebtKind::ChannelUnbind,
                mongodb::bson::serialize_to_bson(&targets),
            ),
            Self::HomeStorageRelease(target) => {
                return Ok((
                    CompensationDebtKind::HomeStorageRelease,
                    encode(target.as_ref())?,
                ));
            }
            Self::HomeReservationRelease(reservation) => {
                return Ok((
                    CompensationDebtKind::HomeStorageRelease,
                    doc! {"reservation": encode(reservation.as_ref())?},
                ));
            }
            Self::HomeReleaseGroup(targets) => (
                CompensationDebtKind::HomeStorageRelease,
                mongodb::bson::serialize_to_bson(&targets),
            ),
        };
        Ok((
            kind,
            doc! {"targets": targets.map_err(|_| WriterError::Invalid("target BSON"))?},
        ))
    }
}

impl OutboxDebtStore {
    // formal: no decision — Forward to the pending authorization.
    pub(super) fn authorize_pending_intent(
        row: &Document,
        resource: &DebtResource,
        intent: &PendingIntent,
    ) -> Result<(), WriterError> {
        pending_auth::authorize_pending(row, resource, intent)
    }

    // formal: blocked — Read the resource and then its Sandbox on the same session through verify_origin_lease and debt_parent_read. | MongoDB driver | The driver call and its session are outside the proof. | outbox::debt_store_mongo_tests::outbox_writer_guard_activation_and_clear_are_fenced
    pub(super) async fn aggregate(
        &self,
        tx: &mut ClientSession,
        origin: &Origin,
    ) -> Result<Document, WriterError> {
        origin.validate()?;
        let collection = match &origin.resource {
            DebtResource::Sandbox(_) => &self.sandboxes,
            DebtResource::Workspace(_) => &self.workspaces,
            DebtResource::Agent(_) => &self.agents,
        };
        let identity = origin_identity(origin);
        let row = debt_rows::read_row(collection, identity.resource, tx)
            .await?
            .ok_or(WriterError::Superseded)?;
        super::fields::verify_origin_lease(&row, origin)?;
        let (sandbox, owner) = (identity.sandbox, identity.owner);
        match debt_parent_read(identity.kind, row.get_str("sandbox_id").ok(), sandbox) {
            DebtParentRead::Itself => {}
            DebtParentRead::Foreign => return Err(WriterError::Invalid("child parent linkage")),
            // The caller must also write its parent admission fence before the
            // child transition so parent retirement conflicts with publication.
            DebtParentRead::Sandbox => {
                debt_rows::read_open_sandbox(&self.sandboxes, sandbox, owner, tx)
                    .await?
                    .ok_or(WriterError::Superseded)?;
            }
        }
        Ok(row)
    }

    // formal: blocked — Look for an earlier row through debt_row_lookup, compare it through debt_target_collision and insert on the same session. | MongoDB driver | The driver call and its session are outside the proof. | outbox::debt_store_mongo_tests::outbox_writer_replay_leaves_transaction_usable
    pub(super) async fn insert_with_extra(
        &self,
        tx: &mut ClientSession,
        envelope: Document,
        extra: Option<(&str, Document)>,
        initial: OutboxStatus,
        now_ms: i64,
        known_debt_ids: Option<&std::collections::BTreeSet<String>>,
    ) -> Result<InsertOutcome, WriterError> {
        let key = string(&envelope, "_id")?;
        let stored = if debt_row_lookup(known_debt_ids.map(|ids| ids.contains(key))) {
            self.read(tx, key).await?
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
        debt_rows::insert_debt(&self.rows, row, tx).await?;
        Ok(InsertOutcome::Inserted)
    }

    // formal: no decision — Read one row on the same session.
    pub(super) async fn read(
        &self,
        tx: &mut ClientSession,
        key: &str,
    ) -> Result<Option<Document>, WriterError> {
        Ok(debt_rows::read_row(&self.rows, key, tx).await?)
    }

    // formal: no decision — Read the guard on the same session and validate it.
    pub(in crate::store) async fn read_guard(
        &self,
        tx: &mut ClientSession,
        guard: &GuardRef,
    ) -> Result<Document, WriterError> {
        let row = self
            .read(tx, &guard.debt_key)
            .await?
            .ok_or(WriterError::Missing)?;
        Self::validate_guard_row(guard, &row)?;
        Ok(row)
    }

    // formal: blocked — Compare the stored identity fields with the guard and validate the stored state. | BSON boundary | The stored document is outside the proof. | outbox::debt_store_mongo_tests::d1_outbox_guard_activates_only_on_rollback_or_preemption
    pub(super) fn validate_guard_row(guard: &GuardRef, row: &Document) -> Result<(), WriterError> {
        let envelope = guard.envelope()?;
        if !same_identity(row, &envelope) {
            return Err(WriterError::DuplicateConflict);
        }
        super::row_state::validate_state(row, CREDENTIAL, Some(&guard.origin))?;
        Ok(())
    }

    // formal: core — Write an open guard once, from exactly the identity that was read. | cma_sandbox_ops::outbox_custody_rules::custody_write_matched
    async fn update_guard(
        &self,
        tx: &mut ClientSession,
        guard: &GuardRef,
        row: &Document,
        update: impl Into<mongodb::options::UpdateModifications>,
    ) -> Result<(), WriterError> {
        let filter = debt_rows::open_guard_filter(guard.envelope()?, row);
        let matched = debt_rows::write_debt(&self.rows, filter, update, tx).await?;
        if !custody_write_matched(matched) {
            return Err(WriterError::Superseded);
        }
        Ok(())
    }

    // formal: core — Compare the recorded resolution and write the one that the rule admits. | cma_sandbox_ops::outbox_debt_write_rules::guard_resolution_write
    pub(super) async fn resolve_guard(
        &self,
        tx: &mut ClientSession,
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
                self.update_guard(tx, guard, row, update).await?;
                Ok(GuardOutcome::Applied(target))
            }
            GuardResolutionWrite::Kept => Ok(GuardOutcome::Existing(current)),
            GuardResolutionWrite::Superseded => Err(WriterError::Superseded),
        }
    }

    // formal: core — Insert a payable debt. An open guard under the same key refuses. | cma_sandbox_ops::outbox_debt_write_rules::payable_debt_stands
    pub(super) async fn put_pending(
        &self,
        tx: &mut ClientSession,
        origin: &Origin,
        intent: &PendingIntent,
        source_guard: Option<&str>,
        now_ms: i64,
        known_debt_ids: Option<&std::collections::BTreeSet<String>>,
    ) -> Result<InsertOutcome, WriterError> {
        let (kind, payload) = intent.immutable_payload(origin)?;
        let mut envelope = origin.envelope(kind)?;
        envelope.insert("payload", payload);
        envelope.insert(
            "source_guard",
            source_guard.map(Bson::from).unwrap_or(Bson::Null),
        );
        let outcome = self
            .insert_with_extra(tx, envelope, None, PENDING, now_ms, known_debt_ids)
            .await?;
        if !payable_debt_stands(existing_status(&outcome)) {
            return Err(WriterError::DuplicateConflict);
        }
        Ok(outcome)
    }
}

// formal: core — Check the status, then the operation kind and then the phase. | cma_sandbox_ops::outbox_debt_write_rules::debt_lease_text
pub(super) fn require_lease(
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
fn existing_status(outcome: &InsertOutcome) -> Option<OutboxStatus> {
    match outcome {
        InsertOutcome::Inserted => None,
        InsertOutcome::Existing(status) => Some(*status),
    }
}

// formal: no decision — Keep each answer of the guarded Sandbox write under its own writer error.
fn reserved_on_sandbox(change: TransitionOutcome) -> Result<(), WriterError> {
    match change {
        TransitionOutcome::Applied => Ok(()),
        TransitionOutcome::StaleFence => Err(WriterError::StaleFence),
        TransitionOutcome::Superseded => Err(WriterError::Superseded),
    }
}

const CREATE_KINDS: &[&str] = &pending_rules::CREATE_KINDS;
pub(super) const RETIRE_KIND: &[&str] = &pending_rules::RETIRE_KIND;

impl DebtWriter for OutboxDebtStore {
    // formal: core — Check the executing create lease and insert the guard. | cma_sandbox_ops::outbox_debt_write_rules::guard_debt_stands
    async fn put_guard(
        &self,
        tx: &mut ClientSession,
        origin: &Origin,
        mint_key: &DerivedOpKey,
        now_ms: i64,
    ) -> Result<GuardRef, WriterError> {
        let origin_row = self.aggregate(tx, origin).await?;
        require_lease(&origin_row, &["provisioning"], CREATE_KINDS, "executing")?;
        let guard = GuardRef {
            origin: origin.clone(),
            debt_key: origin.debt_key(CREDENTIAL),
            mint_key: mint_key.clone(),
        };
        let outcome = self
            .insert_with_extra(tx, guard.envelope()?, None, GUARD, now_ms, None)
            .await?;
        if !guard_debt_stands(existing_status(&outcome)) {
            return Err(WriterError::Superseded);
        }
        Ok(guard)
    }

    // formal: core — Reserve the single dispatch on the Sandbox and then on the guard, both on the same session. | cma_sandbox_ops::outbox_debt_write_rules::mint_dispatch
    async fn record_mint_dispatch_intent(
        &self,
        tx: &mut ClientSession,
        guard: &GuardRef,
        prepared: &PreparedMintIdentity,
    ) -> Result<DispatchReservation, WriterError> {
        let origin = &guard.origin;
        let parent = self.aggregate(tx, origin).await?;
        require_lease(&parent, &["provisioning"], CREATE_KINDS, "executing")?;
        prepared.validate()?;
        let row = self.read_guard(tx, guard).await?;
        let encoded = encode(prepared)?;
        let recorded = optional_document(&row, "prepared")?.map(|stored| *stored == encoded);
        match mint_dispatch(status(&row)?, recorded) {
            MintDispatch::Reserve => {}
            MintDispatch::Existing => return Ok(DispatchReservation::Existing),
            MintDispatch::Conflict => return Err(WriterError::DuplicateConflict),
            MintDispatch::Superseded => return Err(WriterError::Superseded),
        }
        // A single-use dispatch cannot be retried on takeover. Leave half a
        // grant for the POST and durable response, measured on the server.
        let lease = layer2_core::sandbox::lifecycle::ActiveOpLease::LEASE_DURATION;
        let remaining = dispatch_time_left(lease.as_millis() as i64);
        let change = transition_with_fence_where(
            &self.sandboxes,
            tx,
            origin.sandbox_id.as_str(),
            origin.write_fence,
            "provisioning",
            debt_rows::remaining_lease_filter(remaining),
            doc! {"$set": {"mint_dispatch_guard_key": &guard.debt_key}},
        )
        .await
        .map_err(guarded_write_error)?;
        reserved_on_sandbox(change)?;
        let issuing_member = parent
            .get_document("op_lease")
            .and_then(|lease| lease.get_str("owner_member"))
            .map_err(|_| WriterError::Invalid("mint guard missing op_lease.owner_member"))?;
        nonempty(issuing_member)?;
        let fence = signed(origin.write_fence)?;
        let dispatch = debt_rows::mint_dispatch_update(encoded, issuing_member, fence);
        self.update_guard(tx, guard, &row, dispatch).await?;
        Ok(DispatchReservation::Reserved)
    }

    // formal: core — Clear the guard only with the recorded request of the completed mint. | cma_sandbox_ops::outbox_debt_write_rules::mint_clears_guard
    async fn settle_guard(
        &self,
        tx: &mut ClientSession,
        guard: &GuardRef,
        completion: &Op1SuccessAuthority,
    ) -> Result<GuardOutcome, WriterError> {
        let parent = self.aggregate(tx, &guard.origin).await?;
        require_lease(&parent, &["active"], CREATE_KINDS, "executing")?;
        let row = self.read_guard(tx, guard).await?;
        let completed = encode(completion.prepared())?;
        let recorded = optional_document(&row, "prepared")?.map(|stored| *stored == completed);
        if !mint_clears_guard(recorded) {
            return Err(WriterError::Superseded);
        }
        self.resolve_guard(
            tx,
            guard,
            &row,
            GuardResolution::GuardClearedOnSuccess,
            None,
        )
        .await
    }

    // formal: core — After the released owner slot, resolve the guard by whether a request was recorded. | cma_sandbox_ops::outbox_debt_write_rules::rollback_guard
    async fn activate_guard(
        &self,
        tx: &mut ClientSession,
        guard: &GuardRef,
        _rollback: &Op1RollbackAuthority,
        now_ms: i64,
    ) -> Result<GuardOutcome, WriterError> {
        let parent = self.aggregate(tx, &guard.origin).await?;
        require_lease(&parent, &["failed"], CREATE_KINDS, "fencing_rollback")?;
        if !rollback_slot_released(parent.get_bool("owner_slot_released").ok()) {
            return Err(WriterError::Superseded);
        }
        let row = self.read_guard(tx, guard).await?;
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
        self.resolve_guard(tx, guard, &row, resolution, due_at)
            .await
    }

    // formal: no decision — Authorize and store every intent in order on the same session.
    async fn upsert_pending(
        &self,
        tx: &mut ClientSession,
        origin: &Origin,
        intents: &[PendingIntent],
        now_ms: i64,
    ) -> Result<Vec<InsertOutcome>, WriterError> {
        let row = self.aggregate(tx, origin).await?;
        let mut outcomes = Vec::with_capacity(intents.len());
        for intent in intents {
            pending_auth::authorize_pending(&row, &origin.resource, intent)?;
            outcomes.push(
                self.put_pending(tx, origin, intent, None, now_ms, None)
                    .await?,
            );
        }
        Ok(outcomes)
    }

    // formal: no decision — Forward the transfer without prefetched rows.
    async fn transfer_mint_guard(
        &self,
        tx: &mut ClientSession,
        original_guard: &GuardRef,
        winning_origin: &Origin,
        targets: &[CredentialTarget],
        now_ms: i64,
    ) -> Result<RetireCredentialGroup, WriterError> {
        self.transfer_mint_guard_for_retirement(
            tx,
            original_guard,
            winning_origin,
            targets,
            now_ms,
            RetireDebtContext::default(),
            None::<fn(Vec<CredentialTarget>) -> SealedCredentialAuthority>,
        )
        .await
    }

    // formal: no decision — Check the retirement lease, then its sealed groups.
    async fn settled_for_fence(
        &self,
        tx: &mut ClientSession,
        retire_origin: &Origin,
        expected: &ExpectedDebtGroups,
    ) -> Result<SettlementGate, WriterError> {
        let parent = self.aggregate(tx, retire_origin).await?;
        require_lease(&parent, &["retiring", "retired"], RETIRE_KIND, "executing")?;
        self.check_retirement_groups(tx, retire_origin, &parent, expected)
            .await
    }

    // formal: no decision — Forward the owner gate on the same session.
    async fn settled_for_owner(
        &self,
        tx: &mut ClientSession,
        owner: &SubjectId,
    ) -> Result<SettlementGate, WriterError> {
        self.check_owner(tx, owner).await
    }

    // formal: no decision — Forward the released slots on the same session.
    async fn offset_quota_release(
        &self,
        tx: &mut ClientSession,
        owner: &SubjectId,
    ) -> Result<u64, WriterError> {
        self.acknowledge_released_slots(tx, owner).await
    }
}

// formal: no decision — Decode the native origin and use the shared typed retirement comparison.
pub(super) fn reference_matches_retirement(
    row: &Document,
    retire: &Origin,
) -> Result<bool, WriterError> {
    let origin = super::settlement::native_origin(row)?;
    Ok(payable_reference_origin(
        origin.as_ref().map(reference_origin),
        reference_origin(retire),
    ))
}

// formal: no decision — Project the resource tag, exact identifier and admission fence.
fn reference_origin(origin: &Origin) -> ReferenceOrigin<'_> {
    ReferenceOrigin {
        resource: reference_resource(&origin.resource),
        op_id: &origin.op_id,
        op_fence: origin.op_fence,
    }
}

// formal: no decision — Project the original typed resource and exact identifier.
fn reference_resource(resource: &DebtResource) -> ReferenceResource<'_> {
    match resource {
        DebtResource::Sandbox(id) => ReferenceResource::Sandbox(id.as_str()),
        DebtResource::Workspace(id) => ReferenceResource::Workspace(id.as_str()),
        DebtResource::Agent(id) => ReferenceResource::Agent(id.as_str()),
    }
}
