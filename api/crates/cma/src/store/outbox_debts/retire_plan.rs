//! Pure in-memory outbox debt write planning for retirement bulk batches.

use std::collections::BTreeSet;

use super::row_state::guard_resolution;
use super::settlement::prepared;
use super::writer::{require_lease, RETIRE_KIND};
use super::*;
use cma_sandbox_ops::outbox_debt_rules::linked_guard_scope;

pub(in crate::store) enum DebtWriteOp {
    Insert(Document),
    UpdateMatchedOne { filter: Document, update: Document },
}

pub(in crate::store) struct PlannedGuardTransfer {
    pub group: RetireCredentialGroup,
    pub ops: Vec<DebtWriteOp>,
    pub inserted_keys: BTreeSet<String>,
}

impl OutboxDebtStore {
    /// Plan a fresh mint-guard transfer for retirement into write operations
    /// when all inputs are already prefetched and no prior row collides.
    /// Returns `Ok(None)` when the caller should fall back to sequential DB ops.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::store) fn plan_mint_guard_transfer_for_retirement(
        &self,
        guard: &GuardRef,
        retire: &Origin,
        targets: &[CredentialTarget],
        now_ms: i64,
        context: RetireDebtContext<'_>,
        seal_credential: Option<impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority>,
    ) -> Result<Option<PlannedGuardTransfer>, WriterError> {
        let (Some(parent), Some(row), Some(known)) =
            (context.parent, context.guard_row, context.known_debt_ids)
        else {
            return Ok(None);
        };
        retire.validate()?;
        if !matches!(retire.resource, DebtResource::Sandbox(_)) {
            return Err(WriterError::Invalid("sandbox aggregate origin"));
        }
        if parent.get_str("_id").ok() != Some(retire.resource.id()) {
            return Err(WriterError::Superseded);
        }
        super::fields::verify_origin_lease(parent, retire)?;
        require_lease(parent, &["retiring"], RETIRE_KIND, "executing")?;
        let source = &guard.origin;
        if !linked_guard_scope(
            source.resource == retire.resource,
            source.owner_id == retire.owner_id,
            source.sandbox_id == retire.sandbox_id,
            source.write_fence,
            retire.op_fence,
        ) || parent.get_bool("owner_slot_released").ok() != Some(true)
        {
            return Err(WriterError::Invalid("retiring guard lineage"));
        }
        Self::validate_guard_row(guard, row)?;
        let original = guard.origin.reference(CREDENTIAL);
        let successor = retire.reference(CREDENTIAL);
        let link = RetireLink::from(retire);
        let mint = prepared(row)?.map(|identity| identity.target(guard.mint_key.as_str()));
        let stat = status(row)?;
        let resolution = guard_resolution(row)?;
        let mut extra = Vec::new();
        for target in targets {
            if matches!(target, CredentialTarget::Mint { mint_op_id, .. } if mint_op_id == guard.mint_key.as_str())
            {
                if mint.as_ref() != Some(target) {
                    return Err(WriterError::DuplicateConflict);
                }
            } else {
                extra.push(target.clone());
            }
        }

        let mut ops = Vec::with_capacity(2);
        let mut debts = vec![original];
        let mut source_guard = None;
        let mut resolve = None;
        match (stat, resolution) {
            (GUARD, None) => {
                if optional_document(parent, "retirement_preemption")?.is_some() {
                    return Ok(None);
                }
                if guard.origin.write_fence + 1 != retire.op_fence {
                    return Err(WriterError::Superseded);
                }
                if let Some(mint) = mint {
                    extra.push(mint);
                    source_guard = Some(guard.debt_key.as_str());
                    resolve = Some(GuardResolution::TransferredTo {
                        retirement: link,
                        successor_key: successor.key.clone(),
                    });
                } else {
                    resolve = Some(GuardResolution::DispatchNeverReserved {
                        retirement: Some(link),
                    });
                }
            }
            (SETTLED, Some(GuardResolution::DispatchNeverReserved { retirement }))
                if mint.is_none()
                    && retirement.as_ref().is_none_or(|recorded| recorded == &link) => {}
            (
                PENDING | SETTLED | OutboxStatus::DeadLetter,
                Some(GuardResolution::RollbackActivated),
            ) if mint.is_some() => {}
            (SETTLED, Some(GuardResolution::GuardClearedOnSuccess)) => {
                extra.push(mint.ok_or(WriterError::Invalid("successful mint identity"))?);
                source_guard = Some(guard.debt_key.as_str());
                let link_doc = doc! {"retirement": encode(&link)?, "key": &successor.key};
                if let Some(existing) = optional_document(row, "retirement_successor")? {
                    if existing != &link_doc {
                        return Err(WriterError::DuplicateConflict);
                    }
                } else {
                    let mut filter = guard.envelope()?;
                    filter.extend(doc! {
                        "status": SETTLED.as_str(),
                        "guard_resolution": encode(&GuardResolution::GuardClearedOnSuccess)?,
                        "retirement_successor": {"$exists": false},
                    });
                    ops.push(DebtWriteOp::UpdateMatchedOne {
                        filter,
                        update: doc! {"$set": {"retirement_successor": link_doc}},
                    });
                }
            }
            (SETTLED, Some(GuardResolution::TransferredTo { .. })) => return Ok(None),
            _ => return Err(WriterError::Superseded),
        }

        let mut inserted_keys = BTreeSet::new();
        if !extra.is_empty() {
            if known.contains(&successor.key) {
                return Ok(None);
            }
            let intent = PendingIntent::CredentialRevoke(extra);
            let doc = build_pending_doc(retire, &intent, source_guard, now_ms, seal_credential)?;
            inserted_keys.insert(successor.key.clone());
            ops.push(DebtWriteOp::Insert(doc));
            debts.push(successor);
        }
        if let Some(resolution) = resolve {
            let mut filter = guard.envelope()?;
            filter.extend(doc! {
                "status": GUARD.as_str(),
                "guard_resolution": {"$exists": false},
                "prepared": row
                    .get("prepared")
                    .cloned()
                    .unwrap_or_else(|| Bson::Document(doc! {"$exists": false})),
            });
            ops.push(DebtWriteOp::UpdateMatchedOne {
                filter,
                update: doc! {"$set": {
                    "status": SETTLED.as_str(),
                    "guard_resolution": encode(&resolution)?,
                }},
            });
        }
        Ok(Some(PlannedGuardTransfer {
            group: RetireCredentialGroup { debts },
            ops,
            inserted_keys,
        }))
    }

    /// Plan fresh pending retirement debt inserts into write operations when
    /// none of the keys exist in `known_debt_ids`.
    pub(in crate::store) fn plan_pending_debts_for_retirement(
        &self,
        origin: &Origin,
        intents: &[PendingIntent],
        now_ms: i64,
        context: RetireDebtContext<'_>,
        already_planned: &BTreeSet<String>,
        mut seal_credential: Option<
            impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority,
        >,
    ) -> Result<Option<Vec<DebtWriteOp>>, WriterError> {
        if intents.is_empty() && seal_credential.is_none() {
            return Ok(Some(Vec::new()));
        }
        let (Some(parent), Some(known)) = (context.parent, context.known_debt_ids) else {
            return Ok(None);
        };
        origin.validate()?;
        if !matches!(origin.resource, DebtResource::Sandbox(_)) {
            return Err(WriterError::Invalid("sandbox aggregate origin"));
        }
        if parent.get_str("_id").ok() != Some(origin.resource.id()) {
            return Err(WriterError::Superseded);
        }
        super::fields::verify_origin_lease(parent, origin)?;

        let mut seen = already_planned.clone();
        for intent in intents {
            Self::authorize_pending_intent(parent, &origin.resource, intent)?;
            let kind = match intent {
                PendingIntent::CredentialRevoke(_) => CREDENTIAL,
                PendingIntent::ChannelUnbind(_) => CompensationDebtKind::ChannelUnbind,
                PendingIntent::HomeStorageRelease(_)
                | PendingIntent::HomeReservationRelease(_)
                | PendingIntent::HomeReleaseGroup(_) => CompensationDebtKind::HomeStorageRelease,
            };
            let key = origin.debt_key(kind);
            if known.contains(&key) || !seen.insert(key) {
                return Ok(None);
            }
        }
        let mut ops = Vec::with_capacity(intents.len());
        for intent in intents {
            let build = if matches!(intent, PendingIntent::CredentialRevoke(_)) {
                seal_credential.take()
            } else {
                None
            };
            let doc = build_pending_doc(origin, intent, None, now_ms, build)?;
            ops.push(DebtWriteOp::Insert(doc));
        }
        if seal_credential.is_some() {
            return Ok(None);
        }
        Ok(Some(ops))
    }
}

fn build_pending_doc(
    origin: &Origin,
    intent: &PendingIntent,
    source_guard: Option<&str>,
    now_ms: i64,
    seal_credential: Option<impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority>,
) -> Result<Document, WriterError> {
    let mut envelope = if let Some(build) = seal_credential {
        let PendingIntent::CredentialRevoke(targets) = intent.clone().validated(origin)? else {
            return Err(WriterError::Invalid("sealed credential issuance authority"));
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
        envelope.insert(CREDENTIAL_ISSUANCE_AUTHORITY, encode(&authority)?);
        envelope
    } else {
        let (kind, payload) = intent.immutable_payload(origin)?;
        let mut envelope = origin.envelope(kind)?;
        envelope.insert("payload", payload);
        envelope.insert(
            "source_guard",
            source_guard.map(Bson::from).unwrap_or(Bson::Null),
        );
        envelope
    };
    envelope.extend(doc! {
        "status": PENDING.as_str(),
        "created_at_ms": now_ms,
        "next_attempt_at_ms": now_ms,
        "attempts": 0_i64,
        "pending_activated_at_ms": now_ms,
    });
    Ok(envelope)
}
