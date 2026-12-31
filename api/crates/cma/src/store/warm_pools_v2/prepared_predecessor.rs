//! Retire predecessor reservations whose native VCT Home is still owned by its Claim.
//! The predecessor's detach transaction released the Mongo lease and active-claim count.
use crate::store::outbox_debts::DebtOriginExt as _;
use cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS;
use futures_util::TryStreamExt as _;
use layer2_core::{
    operation_keys::DeterministicKeyTree,
    sandbox::WarmSandboxState,
    warm_pool::{WarmPoolLane, SYSTEM_WARM_POOL_OWNER_ID},
    CompensationDebtKind, OutboxStatus, SandboxId, SubjectId,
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
    if authority.claim_name != normalize_k8s_claim_name(&raw_claim)
        || home.receipt != authority.home_receipt
        || home.request != origin.claim.request.home
        || origin.claim.request.runtime_generation != 1
        || origin.claim.name != authority.claim_name
        || origin.claim.uid != authority.claim_uid
        || origin.claim.sandbox_name.as_deref() != Some(authority.sandbox_name.as_str())
        || origin.sandbox_uid != authority.sandbox_uid
        || origin.pvc_uid != authority.pvc_uid
        || home.receipt.storage_reference != authority.pvc_name
        || origin.claim.request.pool.config_sha256 != authority.pool_id
        || origin.claim.request.pool.spec.image.uri != authority.image
        || row.get_str("image").ok() != Some(authority.image.as_str())
    {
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
        .database(&pools.claim_leases.namespace().db)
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
                if pools
                    .sandboxes
                    .find_one(doc! {"_id":id.as_str()})
                    .session(&mut *session)
                    .await?
                    .is_some()
                {
                    return Err(WarmPoolV2StoreError::Conflict(
                        "predecessor_prepared_is_owned",
                    ));
                }
                let guard = exact_debt(debts, original, payload, session).await?.ok_or(
                    WarmPoolV2StoreError::Conflict("predecessor_prepared_guard_missing"),
                )?;
                match guard.get_str("status").ok() {
                    Some("guard_pending") | Some("pending") => {
                        let lease = pools
                            .claim_leases
                            .find_one(doc! {
                                "_id":&payload.claim_key, "pool_id":&payload.pool_id,
                                "sandbox_id":id.as_str(), "owner_id":original.owner_id.as_str(),
                                "claim_name":&payload.claim_name, "op_id":&original.op_id,
                                "op_fence":1_i64,
                            })
                            .session(&mut *session)
                            .await?;
                        if lease.is_none() {
                            return Err(WarmPoolV2StoreError::Conflict(
                                "predecessor_prepared_lease_unproven",
                            ));
                        }
                        activate_exact_cleanup(pools, session, original, payload, now, debts)
                            .await?;
                        reservations
                            .update_one(exact.clone(), doc! {"$set":{"state":"retiring"}})
                            .session(session)
                            .await?;
                    }
                    Some("settled") => {
                        if pools
                            .claim_leases
                            .find_one(doc! {"_id":&payload.claim_key})
                            .session(&mut *session)
                            .await?
                            .is_some()
                        {
                            return Err(WarmPoolV2StoreError::Conflict(
                                "predecessor_prepared_lease_remains",
                            ));
                        }
                        if absence_proven(&guard, payload, evidence) {
                            reservations
                                .delete_one(exact.clone())
                                .session(session)
                                .await?;
                            return Ok(());
                        }
                        if settlement_evidence(&guard) != Some(POOL_CLAIM_ADOPTED_EVIDENCE) {
                            return Err(WarmPoolV2StoreError::Conflict(
                                "predecessor_prepared_adoption_unproven",
                            ));
                        }
                        if let Some(recovery) =
                            exact_debt(debts, retirement, payload, session).await?
                        {
                            match recovery.get_str("status").ok() {
                                Some("pending") if member_matches(&recovery, payload) => {}
                                Some("settled") if absence_proven(&recovery, payload, evidence) => {
                                    reservations
                                        .delete_one(exact.clone())
                                        .session(session)
                                        .await?;
                                }
                                _ => {
                                    return Err(WarmPoolV2StoreError::Conflict(
                                        "predecessor_cleanup_unproven",
                                    ))
                                }
                            }
                        } else {
                            // The old adoption transaction released accounting custody.
                            // Preserve its settlement and enqueue cleanup for the same Claim.
                            pools
                                .outbox
                                .insert_pool_claim_guard(session, retirement, payload, now)
                                .await?;
                            activate_exact_cleanup(pools, session, retirement, payload, now, debts)
                                .await?;
                            reservations
                                .update_one(exact.clone(), doc! {"$set":{"state":"retiring"}})
                                .session(session)
                                .await?;
                        }
                    }
                    _ => {
                        return Err(WarmPoolV2StoreError::Conflict(
                            "predecessor_prepared_guard_terminal",
                        ))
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
        if stored
            .iter()
            .any(|(field, value)| expected.get(field) != Some(value))
        {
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
    let pending = matches!(
        outcome,
        GuardOutcome::Applied(OutboxStatus::Pending)
            | GuardOutcome::Existing(OutboxStatus::Pending)
    );
    let unproven = || WarmPoolV2StoreError::Conflict("predecessor_cleanup_unproven");
    if !pending {
        return Err(unproven());
    }
    let debt = exact_debt(debts, origin, payload, session)
        .await?
        .ok_or_else(unproven)?;
    let stored = debt.get_document("payload").map_err(|_| unproven())?;
    // Old guards predate the adoption checkpoint. Bind the original UIDs
    // before a worker can observe Pending, without replacing a live claim.
    let expected = mongodb::bson::serialize_to_document(payload).map_err(|_| unproven())?;
    if stored.len() != expected.len() {
        let matched = debts
            .update_one(
                doc! {"_id":origin.debt_key(CompensationDebtKind::PoolClaimCleanup),
                "status":"pending", "claim":{"$exists":false}, "payload":stored},
                doc! {"$set":{"payload":expected}},
            )
            .session(session)
            .await?;
        if matched.matched_count != 1 {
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

fn member_matches(row: &Document, payload: &PoolClaimCleanupPayload) -> bool {
    row.get_document("payload")
        .and_then(|body| body.get_str("last_known_sandbox_name"))
        .ok()
        == payload.last_known_sandbox_name.as_deref()
}

fn absence_proven(row: &Document, payload: &PoolClaimCleanupPayload, evidence: &str) -> bool {
    let Some(receipt) = settlement_evidence(row) else {
        return false;
    };
    let matches_claim = receipt == evidence
        || payload
            .claim_uid
            .as_deref()
            .is_some_and(|uid| !uid.is_empty() && receipt == format!("{evidence}:uid:{uid}"));
    matches_claim && member_matches(row, payload)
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
