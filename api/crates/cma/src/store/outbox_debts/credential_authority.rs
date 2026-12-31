use std::borrow::Cow;
use std::collections::BTreeSet;

use layer2_core::sandbox::RetirementAuthorityVersion;

use super::*;
use crate::store::sandbox_credentials::retirement_identity::{
    valid_issuance_digest, valid_issuance_mint_id,
};
use cma_sandbox_ops::outbox_settlement_rules::{
    sealed_credential_entry, sealed_credential_roster, sealed_issuance_provider,
    SealedIssuanceTarget,
};

pub(crate) use cma_sandbox_ops::outbox_candidate::CREDENTIAL_ISSUANCE_AUTHORITY;

pub(crate) use cma_core_store::outbox_debt_storage::RetireDebtPlanContext as RetireDebtContext;

pub(crate) use cma_core_store::outbox_debt_storage::SealedCredentialIssuance;
pub(crate) type SealedCredentialAuthority =
    cma_core_store::outbox_debt_storage::SealedCredentialAuthority<RetirementAuthorityVersion>;
pub(crate) type SealedCredentialTargetAuthority =
    cma_core_store::outbox_debt_storage::SealedCredentialTargetAuthority<RetirementAuthorityVersion>;

fn invalid() -> WriterError {
    WriterError::Invalid("sealed credential issuance authority")
}

// formal: core — Bind exact owner, Sandbox and target roster before applying the proved sealed connection and issuance rules. | cma_sandbox_ops::outbox_settlement_rules::sealed_credential_roster
pub(in crate::store) fn validate_sealed_credential_authority(
    authority: &SealedCredentialAuthority,
    owner: &SubjectId,
    sandbox: &SandboxId,
    targets: &[CredentialTarget],
) -> Result<(), WriterError> {
    if !sealed_credential_roster(
        authority.owner_id.as_str(),
        owner.as_str(),
        authority.sandbox_id.as_str(),
        sandbox.as_str(),
        authority.targets.iter().map(|entry| entry.target.clone()).collect(),
        targets.to_vec(),
    ) {
        return Err(invalid());
    }
    for entry in &authority.targets {
        if !sealed_credential_entry(
            entry.connection_ref.as_deref(),
            entry.original_grant.map(|grant| grant.granted_at_ms),
            entry.issuance.is_some(),
        ) {
            return Err(invalid());
        }
        if let Some(issuance) = &entry.issuance {
            validate_sealed_credential_issuance(issuance, &entry.target)?;
        }
    }
    Ok(())
}

// formal: core — Check exact issuance identity and signed generation before using the existing Mint parser and digest validators. | cma_sandbox_ops::outbox_settlement_rules::sealed_issuance_provider
fn validate_sealed_credential_issuance(
    issuance: &SealedCredentialIssuance,
    target: &CredentialTarget,
) -> Result<(), WriterError> {
    let target = match target {
        CredentialTarget::Key { provider_identity, .. } => SealedIssuanceTarget::Key(provider_identity),
        CredentialTarget::Mint { mint_op_id, provider_identity, request_digest } => {
            SealedIssuanceTarget::Mint {
                operation: mint_op_id,
                provider: provider_identity,
                digest: request_digest,
            }
        }
    };
    let provider_identity = sealed_issuance_provider(
        target,
        &issuance.mint_op_id,
        &issuance.request_digest,
        issuance.generation,
    )
    .ok_or_else(invalid)?;
    if !valid_issuance_mint_id(&issuance.mint_op_id)
        || !valid_issuance_digest(provider_identity)
        || !valid_issuance_digest(&issuance.request_digest)
    {
        return Err(invalid());
    }
    Ok(())
}

pub(crate) fn decode_sealed_credential_authority(
    row: &Document,
) -> Result<Option<SealedCredentialAuthority>, WriterError> {
    let Some(raw) = row.get(CREDENTIAL_ISSUANCE_AUTHORITY) else {
        return Ok(None);
    };
    let lineage: SealedCredentialAuthority =
        mongodb::bson::deserialize_from_bson(raw.clone()).map_err(|_| invalid())?;
    super::settlement::verify_stored_identity(row).map_err(|_| invalid())?;
    let origin = super::settlement::native_origin(row)
        .map_err(|_| invalid())?
        .ok_or_else(invalid)?;
    if row.get_str("kind").ok() != Some(CREDENTIAL.as_str()) {
        return Err(invalid());
    }
    let DebtPayload::Credentials(targets) =
        super::row_state::decode_payload(row, CREDENTIAL, Some(&origin)).map_err(|_| invalid())?
    else {
        return Err(invalid());
    };
    let raw_targets = row
        .get_document("payload")
        .and_then(|payload| payload.get_array("targets"))
        .map_err(|_| invalid())?;
    if raw_targets.len() != targets.len() {
        return Err(invalid());
    }
    validate_sealed_credential_authority(&lineage, &origin.owner_id, &origin.sandbox_id, &targets)?;
    Ok(Some(lineage))
}

impl OutboxDebtStore {
    async fn sandbox_aggregate<'a>(
        &self,
        tx: &mut ClientSession,
        origin: &Origin,
        prefetched: Option<&'a Document>,
    ) -> Result<Cow<'a, Document>, WriterError> {
        if let Some(row) = prefetched {
            origin.validate()?;
            if !matches!(origin.resource, DebtResource::Sandbox(_)) {
                return Err(WriterError::Invalid("sandbox aggregate origin"));
            }
            if row.get_str("_id").ok() != Some(cma_sandbox_ops::outbox_shared_values::debt_resource_text(&origin.resource).0) {
                return Err(WriterError::Superseded);
            }
            super::fields::verify_origin_lease(row, origin)?;
            return Ok(Cow::Borrowed(row));
        }
        Ok(Cow::Owned(self.aggregate(tx, origin).await?))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn put_pending_credential_with_authority(
        &self,
        tx: &mut ClientSession,
        origin: &Origin,
        intent: &PendingIntent,
        source_guard: Option<&str>,
        now_ms: i64,
        known_debt_ids: Option<&BTreeSet<String>>,
        build: impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority,
    ) -> Result<InsertOutcome, WriterError> {
        let PendingIntent::CredentialRevoke(targets) = intent.clone().validated(origin)? else {
            return Err(invalid());
        };
        let authority = build(targets.clone());
        validate_sealed_credential_authority(
            &authority,
            &origin.owner_id,
            &origin.sandbox_id,
            &targets,
        )?;
        let encoded_targets = mongodb::bson::serialize_to_bson(&targets)
            .map_err(|_| WriterError::Invalid("target BSON"))?;
        let mut envelope = origin.envelope(CREDENTIAL)?;
        envelope.insert("payload", doc! {"targets": encoded_targets});
        envelope.insert(
            "source_guard",
            source_guard.map(Bson::from).unwrap_or(Bson::Null),
        );
        let outcome = self
            .insert_with_extra(
                tx,
                envelope,
                Some((CREDENTIAL_ISSUANCE_AUTHORITY, encode(&authority)?)),
                PENDING,
                now_ms,
                known_debt_ids,
            )
            .await?;
        if outcome == InsertOutcome::Existing(GUARD) {
            return Err(WriterError::DuplicateConflict);
        }
        if outcome != InsertOutcome::Inserted {
            self.seal_credential_authority(tx, origin, |_| authority)
                .await?;
        }
        Ok(outcome)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn put_transfer_credential(
        &self,
        tx: &mut ClientSession,
        origin: &Origin,
        targets: Vec<CredentialTarget>,
        source_guard: Option<&str>,
        now_ms: i64,
        known_debt_ids: Option<&BTreeSet<String>>,
        seal_credential: Option<impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority>,
    ) -> Result<(), WriterError> {
        let intent = PendingIntent::CredentialRevoke(targets);
        if let Some(build) = seal_credential {
            self.put_pending_credential_with_authority(
                tx,
                origin,
                &intent,
                source_guard,
                now_ms,
                known_debt_ids,
                build,
            )
            .await?;
        } else {
            self.put_pending(tx, origin, &intent, source_guard, now_ms, known_debt_ids)
                .await?;
        }
        Ok(())
    }

    /// Transfer a mint guard during retirement, attaching the sealed credential
    /// authority on initial insert and reusing in-transaction prefetched state.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::store) async fn transfer_mint_guard_for_retirement(
        &self,
        tx: &mut ClientSession,
        original_guard: &GuardRef,
        winning_origin: &Origin,
        targets: &[CredentialTarget],
        now_ms: i64,
        context: RetireDebtContext<'_>,
        seal_credential: Option<impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority>,
    ) -> Result<RetireCredentialGroup, WriterError> {
        let parent = self
            .sandbox_aggregate(tx, winning_origin, context.parent)
            .await?;
        super::writer::require_lease(
            &parent,
            &["retiring"],
            super::writer::RETIRE_KIND,
            "executing",
        )?;
        let source = &original_guard.origin;
        if source.resource != winning_origin.resource
            || source.sandbox_id != winning_origin.sandbox_id
            || source.owner_id != winning_origin.owner_id
            || source.write_fence >= winning_origin.op_fence
            || parent.get_bool("owner_slot_released").ok() != Some(true)
        {
            return Err(WriterError::Invalid("retiring guard lineage"));
        }
        self.transfer(
            tx,
            original_guard,
            winning_origin,
            &parent,
            targets,
            now_ms,
            context,
            seal_credential,
        )
        .await
    }

    /// Insert pending debts and attach the sealed credential authority to a newly
    /// inserted Retire credential row in the same insert, avoiding a post-insert
    /// readback and update round-trip.
    pub(in crate::store) async fn upsert_pending_with_credential_authority(
        &self,
        tx: &mut ClientSession,
        origin: &Origin,
        intents: &[PendingIntent],
        now_ms: i64,
        context: RetireDebtContext<'_>,
        mut seal_credential: Option<
            impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority,
        >,
    ) -> Result<Vec<InsertOutcome>, WriterError> {
        if intents.is_empty() && seal_credential.is_none() {
            return Ok(Vec::new());
        }
        let row = self.sandbox_aggregate(tx, origin, context.parent).await?;
        if intents.len() > 1 {
            if let Some(known) = context.known_debt_ids {
                let mut seen = BTreeSet::new();
                let mut all_fresh = true;
                for intent in intents {
                    Self::authorize_pending_intent(&row, &origin.resource, intent)?;
                    let kind = match intent {
                        PendingIntent::CredentialRevoke(_) => CREDENTIAL,
                        PendingIntent::ChannelUnbind(_) => CompensationDebtKind::ChannelUnbind,
                        PendingIntent::HomeStorageRelease(_)
                        | PendingIntent::HomeReservationRelease(_)
                        | PendingIntent::HomeReleaseGroup(_) => {
                            CompensationDebtKind::HomeStorageRelease
                        }
                    };
                    let key = origin.debt_key(kind);
                    if known.contains(&key) || !seen.insert(key) {
                        all_fresh = false;
                        break;
                    }
                }
                if all_fresh {
                    let mut documents = Vec::with_capacity(intents.len());
                    for intent in intents {
                        let build = if matches!(intent, PendingIntent::CredentialRevoke(_)) {
                            seal_credential.take()
                        } else {
                            None
                        };
                        let mut envelope = if let Some(build) = build {
                            let PendingIntent::CredentialRevoke(targets) =
                                intent.clone().validated(origin)?
                            else {
                                return Err(invalid());
                            };
                            let authority = build(targets.clone());
                            validate_sealed_credential_authority(
                                &authority,
                                &origin.owner_id,
                                &origin.sandbox_id,
                                &targets,
                            )?;
                            let encoded_targets = mongodb::bson::serialize_to_bson(&targets)
                                .map_err(|_| WriterError::Invalid("target BSON"))?;
                            let mut envelope = origin.envelope(CREDENTIAL)?;
                            envelope.insert("payload", doc! {"targets": encoded_targets});
                            envelope.insert("source_guard", Bson::Null);
                            envelope.insert(CREDENTIAL_ISSUANCE_AUTHORITY, encode(&authority)?);
                            envelope
                        } else {
                            let (kind, payload) = intent.immutable_payload(origin)?;
                            let mut envelope = origin.envelope(kind)?;
                            envelope.insert("payload", payload);
                            envelope.insert("source_guard", Bson::Null);
                            envelope
                        };
                        envelope.extend(doc! {
                            "status": PENDING.as_str(),
                            "created_at_ms": now_ms,
                            "next_attempt_at_ms": now_ms,
                            "attempts": 0_i64,
                            "pending_activated_at_ms": now_ms,
                        });
                        documents.push(envelope);
                    }
                    self.rows
                        .insert_many(documents)
                        .ordered(true)
                        .session(&mut *tx)
                        .await?;
                    if let Some(build) = seal_credential {
                        self.seal_credential_authority(tx, origin, build).await?;
                    }
                    return Ok(vec![InsertOutcome::Inserted; intents.len()]);
                }
            }
        }
        let mut outcomes = Vec::with_capacity(intents.len());
        for intent in intents {
            Self::authorize_pending_intent(&row, &origin.resource, intent)?;
            let build = if matches!(intent, PendingIntent::CredentialRevoke(_)) {
                seal_credential.take()
            } else {
                None
            };
            if let Some(build) = build {
                outcomes.push(
                    self.put_pending_credential_with_authority(
                        tx,
                        origin,
                        intent,
                        None,
                        now_ms,
                        context.known_debt_ids,
                        build,
                    )
                    .await?,
                );
            } else {
                outcomes.push(
                    self.put_pending(tx, origin, intent, None, now_ms, context.known_debt_ids)
                        .await?,
                );
            }
        }
        if let Some(build) = seal_credential {
            self.seal_credential_authority(tx, origin, build).await?;
        }
        Ok(outcomes)
    }

    /// Seal the newly written Retire credential row in the same transaction.
    /// A transferred predecessor keeps its own immutable identity.
    pub(in crate::store) async fn seal_credential_authority(
        &self,
        tx: &mut ClientSession,
        origin: &Origin,
        build: impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority,
    ) -> Result<(), WriterError> {
        let envelope = origin.envelope(CREDENTIAL)?;
        let row = self
            .rows
            .find_one(envelope.clone())
            .session(&mut *tx)
            .await?
            .ok_or(WriterError::Missing)?;
        let DebtPayload::Credentials(targets) =
            super::row_state::decode_payload(&row, CREDENTIAL, Some(origin))?
        else {
            return Err(invalid());
        };
        let authority = build(targets.clone());
        validate_sealed_credential_authority(
            &authority,
            &origin.owner_id,
            &origin.sandbox_id,
            &targets,
        )?;
        if let Some(existing) = decode_sealed_credential_authority(&row)? {
            return if existing == authority {
                Ok(())
            } else {
                Err(WriterError::DuplicateConflict)
            };
        }
        let mut filter = envelope;
        filter.insert("status", PENDING.as_str());
        filter.insert(CREDENTIAL_ISSUANCE_AUTHORITY, doc! {"$exists": false});
        if self
            .rows
            .update_one(
                filter,
                doc! {"$set": {CREDENTIAL_ISSUANCE_AUTHORITY: encode(&authority)?}},
            )
            .session(tx)
            .await?
            .matched_count
            != 1
        {
            return Err(WriterError::Superseded);
        }
        Ok(())
    }
}
