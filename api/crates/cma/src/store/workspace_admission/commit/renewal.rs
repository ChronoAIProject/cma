//! Renew canonical Workspace custody and its ordinary claim in the same transaction.

use super::*;
use cma_am_mongo_primitives::guarded::lifecycle_admission_filter;

pub(in crate::store) async fn renew_workspace_claim(
    store: &MongoSandboxStore,
    claimed: &Workspace,
    requested_until: &str,
    short: bool,
) -> Result<Option<layer2_core::sandbox::store::WorkLeaseGrant>, SandboxStoreError> {
    use crate::store::work_publication::{
        renewal_parent_is_covered, retry_workspace_write, workspace_deadline, FenceError,
    };
    use layer2_core::sandbox::store::{WorkAuthority, WorkLeaseGrant, WORK_RENEW_SECONDS};
    use std::time::Duration;
    use tokio::time::Instant;

    let deadline = if short
        && store.workspace_authority_retry
        && claimed.operation_kind() == Some(MajorOpKind::CreateWorkspace)
        && claimed.work.prepare_recovery.is_none()
    {
        workspace_deadline(claimed)?
            .map(|until| until.min(Instant::now() + Duration::from_secs(WORK_RENEW_SECONDS)))
    } else {
        None
    };
    retry_workspace_write(deadline, "renewal", || async {
        let reuse_parent_fence = short && renewal_parent_is_covered(store, claimed)?;
        let mut session = store.client.start_session().await?;
        start_transaction(&mut session).await.map_err(|error| {
            match error.get_custom::<SandboxStoreError>().cloned() {
                Some(refusal) => FenceError::Domain(refusal),
                None => FenceError::Driver(error),
            }
        })?;
        let outcome = async {
            if reuse_parent_fence {
                WorkAuthority::current()?;
            } else if !crate::store::work_lease_parent::fence_parent_transaction(
                store,
                claimed,
                &mut session,
            )
            .await?
            {
                return Ok(None);
            }

            let identity = crate::store::work_claim_authority::workspace_claim(claimed)?;
            let row = store
                .workspaces
                .find_one(identity.clone())
                .projection(doc! {"op_lease": 1, "workspace_operation_claim": 1})
                .session(&mut session)
                .await?;
            let Some(row) = row else {
                return Ok(None);
            };
            if row.contains_key("op_lease") || row.contains_key("workspace_operation_claim") {
                let operation_fence = row
                    .get_document("op_lease")
                    .ok()
                    .and_then(|lease| {
                        lease
                            .get_i64("op_fence")
                            .or_else(|_| lease.get_i32("op_fence").map(i64::from))
                            .ok()
                    })
                    .and_then(|fence| u64::try_from(fence).ok())
                    .filter(|fence| *fence > 0);
                let Some(operation_fence) = operation_fence else {
                    return Ok(None);
                };
                let revision = signed(claimed.revision, "Workspace claim revision")
                    .map_err(SandboxStoreError::Corrupt)?;
                let guard = lifecycle_admission_filter(
                    claimed.id.as_str(),
                    Some(operation_fence),
                    claimed.status.name(),
                    doc! {"$and": [identity, {"revision": revision}]},
                )
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                return renew_workspace_operation(store, guard, requested_until, &mut session)
                    .await;
            }

            let legacy = doc! {"$and": [identity, {
                "op_lease": {"$exists": false},
                "workspace_operation_claim": {"$exists": false},
            }]};
            if short {
                crate::store::work_lease_renewal::grant_in_transaction(
                    &store.workspaces,
                    legacy,
                    requested_until,
                    &mut session,
                )
                .await
            } else {
                crate::store::work_lease_renewal::renew(
                    &store.workspaces,
                    legacy,
                    requested_until,
                    Some(&mut session),
                )
                .await
                .map(|grant| {
                    grant.map(|expires_at| WorkLeaseGrant {
                        expires_at,
                        valid_for: Duration::ZERO,
                    })
                })
                .map_err(FenceError::Domain)
            }
        }
        .await;
        match outcome {
            Ok(Some(grant)) => match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Some(grant)),
                CommitOutcome::Retry(error) => Err(FenceError::Driver(error)),
                CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                    Err(SandboxStoreError::Unavailable(error.to_string()).into())
                }
            },
            other => {
                if let Err(error) = session.abort_guarded().await {
                    tracing::warn!(%error, "Workspace renewal abort was not acknowledged");
                }
                other
            }
        }
    })
    .await
}

async fn renew_workspace_operation(
    store: &MongoSandboxStore,
    guard: mongodb::bson::Document,
    requested_until: &str,
    session: &mut mongodb::ClientSession,
) -> Result<
    Option<layer2_core::sandbox::store::WorkLeaseGrant>,
    crate::store::work_publication::FenceError,
> {
    use layer2_core::sandbox::store::WorkLeaseGrant;
    use mongodb::{bson::DateTime, options::ReturnDocument};

    let requested = layer2_core::seconds_from_rfc3339(requested_until)
        .and_then(|seconds| seconds.checked_mul(1_000))
        .and_then(|millis| i64::try_from(millis).ok())
        .map(DateTime::from_millis)
        .ok_or(SandboxStoreError::Conflict)?;
    let lease_ms = i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis())
        .map_err(|_| SandboxStoreError::Conflict)?;
    let next = doc! {"$add": [{"$toLong": "$$NOW"}, lease_ms]};
    let until = doc! {"$dateToString": {
        "format": "%Y-%m-%dT%H:%M:%SZ",
        "date": {"$min": [
            {"$max": [{"$convert": {"input": "$work_lease_expires_at", "to": "date", "onError": Bson::Null, "onNull": Bson::Null}}, requested]},
            {"$toDate": next.clone()},
        ]},
        "timezone": "UTC",
    }};
    let row = store
        .workspaces
        .find_one_and_update(
            doc! {"$and": [guard, {
                "document_schema_version": crate::store::work_schema::versions(),
                "$expr": {"$and": [
                    live_workspace_operation_claim(),
                    {"$lte": ["$op_lease.lease_until_ms", next.clone()]},
                    {"$gt": [requested, "$$NOW"]},
                    {"$gt": [until.clone(), {"$dateToString": {
                        "date": "$$NOW", "format": "%Y-%m-%dT%H:%M:%SZ", "timezone": "UTC",
                    }}]},
                ]},
            }]},
            vec![doc! {"$set": {
                "op_lease.lease_until_ms": next,
                "work_lease_expires_at": until.clone(),
                "record.work.lease.expires_at": until,
            }}],
        )
        .return_document(ReturnDocument::After)
        .projection(doc! {
            "work_lease_expires_at": 1,
            "remaining_millis": {"$subtract": [{"$toDate": "$work_lease_expires_at"}, "$$NOW"]},
        })
        .session(session)
        .await?;
    row.map(|row| {
        let until = row
            .get_str("work_lease_expires_at")
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let remaining = row
            .get_i64("remaining_millis")
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        WorkLeaseGrant::new(until.to_owned(), remaining)
    })
    .transpose()
    .map_err(Into::into)
}

pub(super) fn operation_fence_matches_claim() -> mongodb::bson::Document {
    let active = "$op_lease.admitted_fence";
    let bound = "$workspace_operation_claim.admitted_fence";
    let fence = "$op_lease.op_fence";
    let origin = "$workspace_operation_claim.originating_fence";
    let valid_origin = |field| {
        doc! {"$and": [
            {"$in": [{"$type": field}, ["int", "long"]]},
            {"$gt": [field, 0_i64]},
            {"$lte": [field, fence]},
        ]}
    };
    doc! {"$and": [
        {"$in": [{"$type": fence}, ["int", "long"]]},
        {"$in": [{"$type": "$workspace_operation_claim.op_fence"}, ["int", "long"]]},
        {"$gt": [fence, 0_i64]},
        {"$eq": [fence, "$workspace_operation_claim.op_fence"]},
        valid_origin(origin),
        {"$eq": [{"$ifNull": [active, fence]}, origin]},
        {"$or": [
            {"$and": [
                {"$eq": [{"$type": active}, "missing"]},
                {"$eq": [{"$type": bound}, "missing"]},
            ]},
            {"$and": [valid_origin(active), valid_origin(bound), {"$eq": [active, bound]}]},
        ]},
    ]}
}

/// The persisted operation must still match the identity captured at acquisition.
/// Ordinary custody can already be restaged inside the takeover transaction.
pub(in crate::store) fn operation_binding_matches() -> mongodb::bson::Document {
    doc! {"$and": [
        {"$eq": [{"$type": "$op_lease"}, "object"]},
        {"$eq": [{"$type": "$workspace_operation_claim"}, "object"]},
        {"$in": [{"$type": "$op_lease.lease_until_ms"}, ["int", "long"]]},
        {"$in": [{"$type": "$op_lease.deadline_at_ms"}, ["int", "long"]]},
        {"$in": [{"$type": "$workspace_operation_claim.deadline_at_ms"}, ["int", "long"]]},
        {"$in": [{"$type": "$workspace_operation_claim.work_fence"}, ["int", "long"]]},
        {"$eq": [{"$type": "$op_lease.op_id"}, "string"]},
        {"$ne": ["$op_lease.op_id", ""]},
        {"$eq": ["$op_lease.op_id", "$workspace_operation_claim.op_id"]},
        {"$eq": ["$op_lease.op_kind", "$workspace_operation_claim.op_kind"]},
        {"$or": [
            {"$and": [{"$eq": ["$status", "preparing"]}, {"$eq": ["$op_lease.op_kind", "create_workspace"]}]},
            {"$and": [{"$eq": ["$status", "removing"]}, {"$eq": ["$op_lease.op_kind", "remove_workspace"]}]},
        ]},
        operation_fence_matches_claim(),
        {"$eq": ["$op_lease.owner_member", "$workspace_operation_claim.owner_member"]},
        {"$eq": ["$op_lease.phase", "$workspace_operation_claim.phase"]},
        {"$in": ["$op_lease.phase", ["executing", "fencing_rollback"]]},
        {"$eq": ["$op_lease.deadline_at_ms", "$workspace_operation_claim.deadline_at_ms"]},
        {"$gt": ["$workspace_operation_claim.work_fence", 0_i64]},
    ]}
}

pub(in crate::store) fn live_workspace_operation_claim() -> mongodb::bson::Document {
    doc! {"$and": [
        operation_binding_matches(),
        {"$eq": ["$workspace_operation_claim.work_fence", "$record.work.lease.fence"]},
        {"$eq": ["$op_lease.owner_member", "$record.work.lease.holder"]},
        {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
    ]}
}
