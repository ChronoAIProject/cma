use std::borrow::Cow;
use std::collections::BTreeSet;

use layer2_core::sandbox::RetirementAuthorityVersion;

use super::*;
use crate::store::sandbox_credentials::retirement_identity::{
    valid_issuance_digest, valid_issuance_mint_id,
};

pub(crate) const CREDENTIAL_ISSUANCE_AUTHORITY: &str = "credential_issuance_authority";

/// In-transaction prefetched retirement state reused to skip redundant reads
/// during debt publication while running identical validation checks.
#[derive(Clone, Copy, Default)]
pub(crate) struct RetireDebtContext<'a> {
    pub parent: Option<&'a Document>,
    pub guard_row: Option<&'a Document>,
    pub known_debt_ids: Option<&'a BTreeSet<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SealedCredentialAuthority {
    pub owner_id: SubjectId,
    pub sandbox_id: SandboxId,
    pub targets: Vec<SealedCredentialTargetAuthority>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SealedCredentialTargetAuthority {
    pub target: CredentialTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuance: Option<SealedCredentialIssuance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_grant: Option<RetirementAuthorityVersion>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SealedCredentialIssuance {
    pub mint_op_id: String,
    pub request_digest: String,
    pub generation: u64,
}

fn invalid() -> WriterError {
    WriterError::Invalid("sealed credential issuance authority")
}

impl SealedCredentialAuthority {
    // formal: blocked — Validate the sealed credential authority. | cross-crate call | cma-auth proves access_retirement::retirement, retirement_custody::issuance_digest and retirement_custody::issuance_mint_id. CMA passes the owner, sandbox, target set and each decoded grant, connection and issuance. | store::native_retirement_action::capture::tests::seal_preserves_migrated_debt_when_the_native_counter_starts_at_its_fence
    pub(in crate::store) fn validate(
        &self,
        owner: &SubjectId,
        sandbox: &SandboxId,
        targets: &[CredentialTarget],
    ) -> Result<(), WriterError> {
        use cma_auth::access_retirement::{retirement, Action, Entry, Issuance, Observation};
        let captured: BTreeSet<_> = self.targets.iter().map(|entry| &entry.target).collect();
        let entries: Vec<_> = self
            .targets
            .iter()
            .map(|entry| {
                let (issuer, mint) = match &entry.target {
                    CredentialTarget::Key {
                        provider_identity, ..
                    } => (provider_identity, None),
                    CredentialTarget::Mint {
                        provider_identity,
                        mint_op_id,
                        request_digest,
                    } => (
                        provider_identity,
                        Some((mint_op_id.as_str(), request_digest.as_str())),
                    ),
                };
                Entry {
                    reference: entry
                        .connection_ref
                        .as_ref()
                        .map(|r| (r.len(), r.chars().any(char::is_whitespace))),
                    granted_at_ms: entry.original_grant.map(|grant| grant.granted_at_ms),
                    mint,
                    issuance: entry.issuance.as_ref().map(|issue| Issuance {
                        operation: &issue.mint_op_id,
                        digest: &issue.request_digest,
                        generation: issue.generation,
                        valid_operation: valid_issuance_mint_id(&issue.mint_op_id),
                        valid_digest: valid_issuance_digest(&issue.request_digest),
                        valid_issuer: valid_issuance_digest(issuer),
                    }),
                }
            })
            .collect();
        match retirement(Observation::Seal {
            owner: owner.as_str(),
            sealed_owner: self.owner_id.as_str(),
            sandbox: sandbox.as_str(),
            sealed_sandbox: self.sandbox_id.as_str(),
            entries: &entries,
            distinct: captured.len(),
            same_targets: captured == targets.iter().collect(),
        }) {
            Action::Covered => Ok(()),
            _ => Err(invalid()),
        }
    }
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
    lineage.validate(&origin.owner_id, &origin.sandbox_id, &targets)?;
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
            if row.get_str("_id").ok() != Some(origin.resource.id()) {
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
        authority.validate(&origin.owner_id, &origin.sandbox_id, &targets)?;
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
                            authority.validate(&origin.owner_id, &origin.sandbox_id, &targets)?;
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
        authority.validate(&origin.owner_id, &origin.sandbox_id, &targets)?;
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
