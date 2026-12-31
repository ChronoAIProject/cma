use super::*;
use cma_sandbox_ops::outbox_payable_mint_rules::{
    payable_reference_origin, ReferenceOrigin, ReferenceResource,
};
use cma_sandbox_ops::outbox_pending_authorization_rules as pending_rules;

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
    pub(super) fn authorize_pending_intent(
        row: &Document,
        resource: &DebtResource,
        intent: &PendingIntent,
    ) -> Result<(), WriterError> {
        pending_auth::authorize_pending(row, resource, intent)
    }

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
        let row = collection
            .find_one(doc! {"_id": cma_sandbox_ops::outbox_shared_values::debt_resource_text(&origin.resource).0})
            .session(&mut *tx)
            .await?
            .ok_or(WriterError::Superseded)?;
        super::fields::verify_origin_lease(&row, origin)?;
        if !matches!(origin.resource, DebtResource::Sandbox(_)) {
            if row.get_str("sandbox_id").ok() != Some(origin.sandbox_id.as_str()) {
                return Err(WriterError::Invalid("child parent linkage"));
            }
            // The caller must also write its parent admission fence before the
            // child transition so parent retirement conflicts with publication.
            let parent = self
                .sandboxes
                .find_one(doc! {
                    "_id": origin.sandbox_id.as_str(), "owner": origin.owner_id.as_str(),
                    "status": {"$nin": ["retiring", "retired"]},
                })
                .session(&mut *tx)
                .await?;
            if parent.is_none() {
                return Err(WriterError::Superseded);
            }
        }
        Ok(row)
    }

    pub(super) async fn insert_with_extra(
        &self,
        tx: &mut ClientSession,
        mut envelope: Document,
        extra: Option<(&str, Document)>,
        initial: OutboxStatus,
        now_ms: i64,
        known_debt_ids: Option<&std::collections::BTreeSet<String>>,
    ) -> Result<InsertOutcome, WriterError> {
        let key = string(&envelope, "_id")?;
        if known_debt_ids.is_none_or(|ids| ids.contains(key)) {
            if let Some(row) = self.read(tx, key).await? {
                if !same_identity(&row, &envelope) {
                    return Err(WriterError::DuplicateConflict);
                }
                return Ok(InsertOutcome::Existing(status(&row)?));
            }
        }
        if let Some((field, value)) = extra {
            envelope.insert(field, value);
        }
        envelope.extend(doc! {
            "status": initial.as_str(), "created_at_ms": now_ms,
            "next_attempt_at_ms": now_ms, "attempts": 0_i64,
        });
        if initial == PENDING {
            envelope.insert("pending_activated_at_ms", now_ms);
        }
        // A concurrent insert may abort this transaction. Preserve Mongo's
        // original error and let the caller replay under a fresh snapshot.
        self.rows.insert_one(envelope).session(tx).await?;
        Ok(InsertOutcome::Inserted)
    }

    pub(super) async fn read(
        &self,
        tx: &mut ClientSession,
        key: &str,
    ) -> Result<Option<Document>, WriterError> {
        Ok(self.rows.find_one(doc! {"_id": key}).session(tx).await?)
    }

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

    pub(super) fn validate_guard_row(guard: &GuardRef, row: &Document) -> Result<(), WriterError> {
        let envelope = guard.envelope()?;
        if !same_identity(row, &envelope) {
            return Err(WriterError::DuplicateConflict);
        }
        super::row_state::validate_state(row, CREDENTIAL, Some(&guard.origin))?;
        Ok(())
    }

    async fn update_guard(
        &self,
        tx: &mut ClientSession,
        guard: &GuardRef,
        row: &Document,
        update: impl Into<mongodb::options::UpdateModifications>,
    ) -> Result<(), WriterError> {
        let mut filter = guard.envelope()?;
        filter.extend(doc! {
            "status": GUARD.as_str(), "guard_resolution": {"$exists": false},
            "prepared": row.get("prepared").cloned().unwrap_or_else(|| Bson::Document(doc! {"$exists": false})),
        });
        if self
            .rows
            .update_one(filter, update)
            .session(tx)
            .await?
            .matched_count
            != 1
        {
            return Err(WriterError::Superseded);
        }
        Ok(())
    }

    pub(super) async fn resolve_guard(
        &self,
        tx: &mut ClientSession,
        guard: &GuardRef,
        row: &Document,
        resolution: GuardResolution,
        due_at: Option<i64>,
    ) -> Result<GuardOutcome, WriterError> {
        let target = if due_at.is_some() { PENDING } else { SETTLED };
        let current = status(row)?;
        let encoded = encode(&resolution)?;
        if let Some(existing) = optional_document(row, "guard_resolution")? {
            let compatible = if target == PENDING {
                current != GUARD
            } else {
                current == SETTLED
            };
            return if *existing == encoded && compatible {
                Ok(GuardOutcome::Existing(current))
            } else {
                Err(WriterError::Superseded)
            };
        }
        if current != GUARD {
            return Err(WriterError::Superseded);
        }
        let mut update = doc! {"status": target.as_str(), "guard_resolution": encoded};
        if let Some(due_at) = due_at {
            update.insert("next_attempt_at_ms", due_at);
            update.insert("pending_activated_at_ms", due_at);
        }
        self.update_guard(tx, guard, row, doc! {"$set": update})
            .await?;
        Ok(GuardOutcome::Applied(target))
    }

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
        if outcome == InsertOutcome::Existing(GUARD) {
            return Err(WriterError::DuplicateConflict);
        }
        Ok(outcome)
    }
}

pub(super) fn require_lease(
    row: &Document,
    statuses: &[&str],
    kinds: &[&str],
    phase: &str,
) -> Result<(), WriterError> {
    let lease = row
        .get_document("op_lease")
        .map_err(|_| WriterError::Superseded)?;
    if !statuses.contains(&string(row, "status")?)
        || !kinds.contains(&string(lease, "op_kind")?)
        || string(lease, "phase")? != phase
    {
        return Err(WriterError::Superseded);
    }
    Ok(())
}

const CREATE_KINDS: &[&str] = &pending_rules::CREATE_KINDS;
pub(super) const RETIRE_KIND: &[&str] = &pending_rules::RETIRE_KIND;

impl DebtWriter for OutboxDebtStore {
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
        if !matches!(
            self.insert_with_extra(tx, guard.envelope()?, None, GUARD, now_ms, None)
                .await?,
            InsertOutcome::Inserted | InsertOutcome::Existing(GUARD)
        ) {
            return Err(WriterError::Superseded);
        }
        Ok(guard)
    }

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
        if status(&row)? != GUARD {
            return Err(WriterError::Superseded);
        }
        let encoded = encode(prepared)?;
        if let Some(existing) = optional_document(&row, "prepared")? {
            return if *existing == encoded {
                Ok(DispatchReservation::Existing)
            } else {
                Err(WriterError::DuplicateConflict)
            };
        }
        // A single-use dispatch cannot be retried on takeover. Leave half a
        // grant for the POST and durable response, measured on the server.
        let remaining =
            (layer2_core::sandbox::lifecycle::ActiveOpLease::LEASE_DURATION / 2).as_millis() as i64;
        let change = transition_with_fence_where(
            &self.sandboxes,
            tx,
            origin.sandbox_id.as_str(),
            origin.write_fence,
            "provisioning",
            doc! {"$expr":{"$gt":["$op_lease.lease_until_ms",
            {"$add":[{"$toLong":"$$NOW"},remaining]}]}},
            doc! {"$set": {"mint_dispatch_guard_key": &guard.debt_key}},
        )
        .await
        .map_err(guarded_write_error)?;
        match change {
            TransitionOutcome::Applied => {}
            TransitionOutcome::StaleFence => return Err(WriterError::StaleFence),
            TransitionOutcome::Superseded => return Err(WriterError::Superseded),
        }
        let issuing_member = parent
            .get_document("op_lease")
            .and_then(|lease| lease.get_str("owner_member"))
            .map_err(|_| WriterError::Invalid("mint guard missing op_lease.owner_member"))?;
        nonempty(issuing_member)?;
        let dispatch = vec![doc! {"$set": {
            "prepared": {"$literal": encoded},
            "mint_issuing_member": issuing_member,
            "mint_issuing_fence": signed(origin.write_fence)?,
            "mint_dispatched_at_ms": {"$toLong": "$$NOW"},
        }}];
        self.update_guard(tx, guard, &row, dispatch).await?;
        Ok(DispatchReservation::Reserved)
    }

    async fn settle_guard(
        &self,
        tx: &mut ClientSession,
        guard: &GuardRef,
        completion: &Op1SuccessAuthority,
    ) -> Result<GuardOutcome, WriterError> {
        let parent = self.aggregate(tx, &guard.origin).await?;
        require_lease(&parent, &["active"], CREATE_KINDS, "executing")?;
        let row = self.read_guard(tx, guard).await?;
        if optional_document(&row, "prepared")? != Some(&encode(completion.prepared())?) {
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

    async fn activate_guard(
        &self,
        tx: &mut ClientSession,
        guard: &GuardRef,
        _rollback: &Op1RollbackAuthority,
        now_ms: i64,
    ) -> Result<GuardOutcome, WriterError> {
        let parent = self.aggregate(tx, &guard.origin).await?;
        require_lease(&parent, &["failed"], CREATE_KINDS, "fencing_rollback")?;
        if parent.get_bool("owner_slot_released").ok() != Some(true) {
            return Err(WriterError::Superseded);
        }
        let row = self.read_guard(tx, guard).await?;
        if optional_document(&row, "prepared")?.is_some() {
            self.resolve_guard(
                tx,
                guard,
                &row,
                GuardResolution::RollbackActivated,
                Some(now_ms),
            )
            .await
        } else {
            self.resolve_guard(
                tx,
                guard,
                &row,
                GuardResolution::DispatchNeverReserved { retirement: None },
                None,
            )
            .await
        }
    }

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

    async fn settled_for_owner(
        &self,
        tx: &mut ClientSession,
        owner: &SubjectId,
    ) -> Result<SettlementGate, WriterError> {
        self.check_owner(tx, owner).await
    }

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
