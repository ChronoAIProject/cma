//! Retire predecessor reservations whose native VCT Home is still owned by its Claim.
//! The predecessor's detach transaction released the Mongo lease and active-claim count.
use cma_pools::{
    claim_cleanup_policy::pool_write_matched,
    member_custody::same_optional_text,
    predecessor_retirement::{
        claim_absence_proved, cleanup_fields_kept, cleanup_identities_missing, cleanup_waits,
        detached_member_agrees, predecessor_guard, predecessor_owner_refusal, predecessor_refusal,
        predecessor_step, retirement_step, CleanupReceipt, DetachedMember, DetachedRow, EndedClaim,
        PredecessorStep, RetirementDebt, RetirementStep,
    },
};
use cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS;
use futures_util::TryStreamExt as _;
use layer2_core::{
    operation_keys::DeterministicKeyTree,
    sandbox::WarmSandboxState,
    warm_pool::{WarmPoolLane, SYSTEM_WARM_POOL_OWNER_ID},
    CompensationDebtKind, SandboxId, SubjectId,
};
use mongodb::{
    bson::{doc, DateTime, Document},
    ClientSession, Collection,
};

use super::{
    adapter_contract::DetachedHomeAuthority, layer3_bridge::normalize_k8s_claim_name,
    MongoWarmPoolV2Store, WarmPoolV2StoreError,
};
use crate::store::outbox_debts::{
    DebtResource, GuardOutcome, Origin, PoolClaimCleanupPayload, WriterError,
    POOL_CLAIM_ADOPTED_EVIDENCE,
};

pub(super) fn thin_reservation_filter() -> Document {
    doc! {
        "kind": "reservation",
        "state": {"$in": ["bootstrapping", "retiring"]},
        "record": {"$exists": false},
        "warm_pool_v2_detached_authority": {"$type": "object"},
    }
}

/// The write that ends one pass over an old row.
enum RowEnd {
    Keep,
    Retire,
    Delete,
}

// formal: blocked — Read the old row, its Sandbox, its first cleanup and its lease in one transaction, and write the chosen step. | mongodb::ClientSession and layer3_adapter values | cma_pools::predecessor_retirement decides in detached_member_agrees, predecessor_owner_refusal, predecessor_step and retirement_step. A stored Sandbox with this ID refuses before the cleanup is read. | sandbox::worker_tests::native_prepared_cold_am_tests::v2_predecessor_tests::predecessor_slot_retires_its_adopted_home_after_release_cutover
async fn recover_predecessor(
    pools: &MongoWarmPoolV2Store,
    reservations: &Collection<Document>,
    row: &Document,
    now: i64,
) -> Result<(), WarmPoolV2StoreError> {
    let invalid = || WarmPoolV2StoreError::Invalid("predecessor_prepared_authority");
    let id = SandboxId(row.get_str("_id").map_err(|_| invalid())?.into());
    let encoded = row
        .get_document("warm_pool_v2_detached_authority")
        .map_err(|_| invalid())?;
    let authority: DetachedHomeAuthority =
        mongodb::bson::deserialize_from_document(encoded.clone()).map_err(|_| invalid())?;
    let home = &authority.home_attachment;
    home.validate_for(id.as_str()).map_err(|_| invalid())?;
    let origin = home
        .receipt
        .native_authority
        .as_deref()
        .ok_or_else(invalid)?;
    let raw_claim = DeterministicKeyTree::pool_claim_name(&pools.deployment_id, id.as_str(), 1);
    let claim = &origin.claim;
    let stored = DetachedMember {
        claim: &authority.claim_name,
        claim_uid: &authority.claim_uid,
        sandbox: Some(&authority.sandbox_name),
        sandbox_uid: &authority.sandbox_uid,
        volume: &authority.pvc_name,
        volume_uid: &authority.pvc_uid,
        pool: &authority.pool_id,
        image: &authority.image,
    };
    let named = DetachedMember {
        claim: &claim.name,
        claim_uid: &claim.uid,
        sandbox: claim.sandbox_name.as_deref(),
        sandbox_uid: &origin.sandbox_uid,
        volume: &home.receipt.storage_reference,
        volume_uid: &origin.pvc_uid,
        pool: &claim.request.pool.config_sha256,
        image: &claim.request.pool.spec.image.uri,
    };
    let first = DetachedRow {
        claim: &normalize_k8s_claim_name(&raw_claim),
        image: row.get_str("image").ok(),
        generation: claim.request.runtime_generation,
        same_receipt: home.receipt == authority.home_receipt,
        same_request: home.request == claim.request.home,
    };
    if !detached_member_agrees(&stored, &named, &first) {
        return Err(invalid());
    }

    let original = refill_origin(&id, format!("prepared-refill:{}", id.as_str()), 1);
    // Compensation keys include the resource and fence. Adoption already
    // settled fence 1, so retirement must have a new debt at fence 2.
    let retirement = refill_origin(
        &id,
        format!("retire-prepared-predecessor:{}", id.as_str()),
        2,
    );
    let payload = PoolClaimCleanupPayload {
        claim_key: original.key_tree().pool_claim_lease_key().to_string(),
        pool_id: authority.pool_id,
        claim_name: authority.claim_name.clone(),
        sandbox_id: id.to_string(),
        is_prepared_refill: true,
        claim_uid: Some(authority.claim_uid),
        last_known_sandbox_name: Some(authority.sandbox_name),
        last_known_sandbox_uid: Some(authority.sandbox_uid),
        last_known_pvc_uid: Some(authority.pvc_uid),
    };
    let evidence = format!("k8s-claim-absent:{}", authority.claim_name);
    let exact = doc! {
        "_id":id.as_str(),
        "kind":"reservation",
        "state":row.get_str("state").map_err(|_| invalid())?,
        "image":&authority.image,
        "record":{"$exists":false},
        "warm_pool_v2_detached_authority":encoded,
    };
    let debts = pools
        .client
        .database(&pools.targets.namespace().db)
        .collection::<Document>(OUTBOX_DEBTS);
    pools
        .run_snapshot_tx(|session, _| {
            let (id, original, retirement, payload, evidence, exact, debts) = (
                &id,
                &original,
                &retirement,
                &payload,
                &evidence,
                &exact,
                &debts,
            );
            Box::pin(async move {
                if reservations
                    .find_one(exact.clone())
                    .session(&mut *session)
                    .await?
                    .is_none()
                {
                    return Ok(());
                }
                let sandbox = pools
                    .sandboxes
                    .find_one(doc! {"_id":id.as_str()})
                    .session(&mut *session)
                    .await?;
                if let Some(refusal) = predecessor_owner_refusal(sandbox.is_some()) {
                    return Err(WarmPoolV2StoreError::Conflict(predecessor_refusal(refusal)));
                }
                let guard = exact_debt(debts, original, payload, session).await?.ok_or(
                    WarmPoolV2StoreError::Conflict("predecessor_prepared_guard_missing"),
                )?;
                let state = predecessor_guard(guard.get_str("status").ok());
                let lookup = cma_pools::plan_predecessor_claim_lease(
                    state,
                    cma_pools::PoolClaimLeaseIdentity {
                        claim_key: &payload.claim_key,
                        pool_id: &payload.pool_id,
                        sandbox_id: id.as_str(),
                        owner_id: original.owner_id.as_str(),
                        claim_name: &payload.claim_name,
                        op_id: &original.op_id,
                    },
                );
                let leased = pools
                    .pools
                    .has_predecessor_claim_lease_in_session(&lookup, &mut *session)
                    .await?;
                let absent = absence_proven(&guard, payload, evidence);
                let adopted = same_optional_text(
                    settlement_evidence(&guard),
                    Some(POOL_CLAIM_ADOPTED_EVIDENCE),
                );
                let ends = match predecessor_step(state, leased, absent, adopted) {
                    PredecessorStep::EndClaim => {
                        activate_exact_cleanup(pools, session, original, payload, now, debts)
                            .await?;
                        RowEnd::Retire
                    }
                    PredecessorStep::Delete => RowEnd::Delete,
                    PredecessorStep::CheckRetirement => {
                        let recovery = exact_debt(debts, retirement, payload, session).await?;
                        let debt = recovery.as_ref().map(|debt| RetirementDebt {
                            status: debt.get_str("status").ok(),
                            same_member: member_matches(debt, payload),
                            absent: absence_proven(debt, payload, evidence),
                        });
                        match retirement_step(debt) {
                            RetirementStep::Start => {
                                // The old adoption transaction released accounting custody.
                                // Preserve its settlement and enqueue cleanup for the same Claim.
                                pools
                                    .outbox
                                    .insert_pool_claim_guard(session, retirement, payload, now)
                                    .await?;
                                activate_exact_cleanup(
                                    pools, session, retirement, payload, now, debts,
                                )
                                .await?;
                                RowEnd::Retire
                            }
                            RetirementStep::Wait => RowEnd::Keep,
                            RetirementStep::Delete => RowEnd::Delete,
                            RetirementStep::Refuse => {
                                return Err(WarmPoolV2StoreError::Conflict(
                                    "predecessor_cleanup_unproven",
                                ))
                            }
                        }
                    }
                    PredecessorStep::Refuse(refusal) => {
                        return Err(WarmPoolV2StoreError::Conflict(predecessor_refusal(refusal)))
                    }
                };
                match ends {
                    RowEnd::Keep => {}
                    RowEnd::Retire => {
                        reservations
                            .update_one(exact.clone(), doc! {"$set":{"state":"retiring"}})
                            .session(session)
                            .await?;
                    }
                    RowEnd::Delete => {
                        reservations
                            .delete_one(exact.clone())
                            .session(session)
                            .await?;
                    }
                }
                Ok(())
            })
        })
        .await
}

fn refill_origin(id: &SandboxId, op_id: String, fence: u64) -> Origin {
    Origin {
        resource: DebtResource::Sandbox(id.clone()),
        sandbox_id: id.clone(),
        owner_id: SubjectId::new(SYSTEM_WARM_POOL_OWNER_ID),
        op_id,
        op_fence: fence,
        write_fence: fence,
    }
}

async fn exact_debt(
    debts: &Collection<Document>,
    origin: &Origin,
    payload: &PoolClaimCleanupPayload,
    session: &mut ClientSession,
) -> Result<Option<Document>, WarmPoolV2StoreError> {
    let row = debts
        .find_one(doc! {
            "_id":origin.debt_key(CompensationDebtKind::PoolClaimCleanup),
            "kind":"pool_claim_cleanup", "sandbox_id":&payload.sandbox_id,
            "resource_kind":"sandbox", "resource_id":&payload.sandbox_id,
            "owner_id":origin.owner_id.as_str(), "op_id":&origin.op_id,
            "op_fence":super::documents::signed_u64(origin.op_fence, "op_fence")?,
            "payload.claim_key":&payload.claim_key, "payload.pool_id":&payload.pool_id,
            "payload.claim_name":&payload.claim_name, "payload.sandbox_id":&payload.sandbox_id,
            "payload.is_prepared_refill":true,
        })
        .session(session)
        .await?;
    if let Some(row) = &row {
        let stored = row
            .get_document("payload")
            .map_err(|_| WarmPoolV2StoreError::Invalid("predecessor_cleanup_payload"))?;
        let expected = mongodb::bson::serialize_to_document(payload)
            .map_err(|_| WarmPoolV2StoreError::Invalid("predecessor_cleanup_payload"))?;
        // Legacy guards may lack checkpoints, but no stored identity may change.
        let unchanged: Vec<_> = stored
            .iter()
            .map(|(field, value)| expected.get(field) == Some(value))
            .collect();
        if !cleanup_fields_kept(&unchanged) {
            return Err(WarmPoolV2StoreError::Conflict(
                "predecessor_cleanup_identity_changed",
            ));
        }
    }
    Ok(row)
}

async fn activate_exact_cleanup(
    pools: &MongoWarmPoolV2Store,
    session: &mut ClientSession,
    origin: &Origin,
    payload: &PoolClaimCleanupPayload,
    now: i64,
    debts: &Collection<Document>,
) -> Result<(), WarmPoolV2StoreError> {
    let outcome = pools
        .outbox
        .activate_pool_claim_guard_on_abort(
            session,
            &origin.debt_key(CompensationDebtKind::PoolClaimCleanup),
            payload.last_known_sandbox_name.as_deref(),
            now,
        )
        .await?;
    let (GuardOutcome::Applied(status) | GuardOutcome::Existing(status)) = outcome;
    let unproven = || WarmPoolV2StoreError::Conflict("predecessor_cleanup_unproven");
    if !cleanup_waits(status) {
        return Err(unproven());
    }
    let debt = exact_debt(debts, origin, payload, session)
        .await?
        .ok_or_else(unproven)?;
    let stored = debt.get_document("payload").map_err(|_| unproven())?;
    // Old guards predate the adoption checkpoint. Bind the original UIDs
    // before a worker can observe Pending, without replacing a live claim.
    let expected = mongodb::bson::serialize_to_document(payload).map_err(|_| unproven())?;
    if cleanup_identities_missing(stored.len(), expected.len()) {
        let matched = debts
            .update_one(
                doc! {"_id":origin.debt_key(CompensationDebtKind::PoolClaimCleanup),
                "status":"pending", "claim":{"$exists":false}, "payload":stored},
                doc! {"$set":{"payload":expected}},
            )
            .session(session)
            .await?;
        if !pool_write_matched(matched.matched_count) {
            return Err(unproven());
        }
    }
    Ok(())
}

fn settlement_evidence(row: &Document) -> Option<&str> {
    row.get_document("settlement")
        .and_then(|settled| settled.get_str("evidence_id"))
        .ok()
}

fn cleanup_member(row: &Document) -> Option<&str> {
    row.get_document("payload")
        .and_then(|body| body.get_str("last_known_sandbox_name"))
        .ok()
}

fn member_matches(row: &Document, payload: &PoolClaimCleanupPayload) -> bool {
    same_optional_text(
        cleanup_member(row),
        payload.last_known_sandbox_name.as_deref(),
    )
}

fn absence_proven(row: &Document, payload: &PoolClaimCleanupPayload, evidence: &str) -> bool {
    claim_absence_proved(
        &CleanupReceipt {
            evidence: settlement_evidence(row),
            member: cleanup_member(row),
        },
        &EndedClaim {
            absent: evidence,
            uid: payload.claim_uid.as_deref(),
            member: payload.last_known_sandbox_name.as_deref(),
        },
    )
}

pub(super) async fn recover_lane_predecessors(
    pools: &MongoWarmPoolV2Store,
    native_prepared: &Collection<Document>,
    lane: WarmPoolLane,
) -> Result<(), String> {
    let mut predecessor = thin_reservation_filter();
    predecessor.insert("machine", super::prepared_buffer::lane_channel(lane));
    let mut rows = native_prepared
        .find(predecessor)
        .await
        .map_err(|error| error.to_string())?;
    while let Some(row) = rows.try_next().await.map_err(|error| error.to_string())? {
        match recover_predecessor(
            pools,
            native_prepared,
            &row,
            DateTime::now().timestamp_millis(),
        )
        .await
        {
            Ok(()) => {}
            Err(WarmPoolV2StoreError::Invalid(reason) | WarmPoolV2StoreError::Conflict(reason)) => {
                tracing::warn!(
                    lane = lane.as_str(),
                    reason,
                    "prepared predecessor held for recovery"
                );
            }
            Err(WarmPoolV2StoreError::Outbox(error)) if !matches!(error, WriterError::Mongo(_)) => {
                tracing::warn!(lane = lane.as_str(), %error, "prepared predecessor cleanup held");
            }
            Err(error) => return Err(error.to_string()),
        }
    }
    Ok(())
}

pub(super) fn parse_slot_state(raw: &str) -> Option<WarmSandboxState> {
    match raw {
        "preparing" => Some(WarmSandboxState::Preparing),
        "installing" => Some(WarmSandboxState::Bootstrapping),
        "retiring" => Some(WarmSandboxState::Retiring),
        "ready" => Some(WarmSandboxState::Ready),
        _ => None,
    }
}

pub(super) fn extract_slot_image(doc: &Document) -> Option<String> {
    doc.get_document("record")
        .ok()
        .and_then(|record| record.get_document("payload").ok())
        .and_then(|payload| payload.get_document("plan").ok())
        .and_then(|plan| plan.get_str("runtime_version").ok())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn predecessor_accepts_original_and_legacy_receipts_but_rejects_replacements() {
        let payload = PoolClaimCleanupPayload {
            claim_key: "claim-key".into(),
            pool_id: "pool".into(),
            claim_name: "original-claim".into(),
            sandbox_id: "prepared-slot".into(),
            is_prepared_refill: true,
            claim_uid: Some("original-uid".into()),
            last_known_sandbox_name: Some("original-member".into()),
            last_known_sandbox_uid: None,
            last_known_pvc_uid: None,
        };
        let legacy = "k8s-claim-absent:original-claim";
        let check = |receipt: &str, member: &str| {
            let debt = doc! {
                "payload": {"last_known_sandbox_name": member},
                "settlement": {"evidence_id": receipt},
            };
            absence_proven(&debt, &payload, legacy)
        };
        let current = format!("{legacy}:uid:original-uid");
        assert!(check(legacy, "original-member"));
        assert!(check(&current, "original-member"));
        assert!(!check(&current, "replacement-member"));
        assert!(!check(&format!("{legacy}:uid:other"), "original-member"));
        assert!(!check(&format!("{legacy}:uid:"), "original-member"));
        assert!(!check(
            "k8s-claim-absent:other:uid:original-uid",
            "original-member"
        ));
    }
}
