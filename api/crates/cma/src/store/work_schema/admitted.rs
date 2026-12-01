use super::*;
use crate::sandbox::worker::{CREDENTIAL_EXPIRY_MARGIN, CREDENTIAL_ROTATION_AGE};
use crate::store::MongoSandboxStore;
use futures_util::TryStreamExt as _;
use layer2_core::agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{SandboxStoreError, MAX_PAGE_SIZE};
use layer2_core::{sandbox_shard_id, SandboxId, SubjectId};

pub(in crate::store) fn sandbox_work_discovery(now: &str) -> Document {
    use super::super::{
        sandbox_mongo::DOCUMENT_SCHEMA_VERSION, sandbox_quarantine::exclude,
        work_claim_authority::without_ledger_maintenance,
    };

    super::query(exclude(without_ledger_maintenance(doc! {
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "$nor": [{"record.lifecycle.retirement_archive.verified": {"$type": "null"}}],
        "work_ready_at": { "$lte": now },
        "$and": [
            {"$or": [
                {"status": {"$ne": "retired"}, "work_pending": true},
                {"status": "retired", "op_lease.op_kind": "retire_sandbox",
                 "retirement_seal.receipt": {"$type": "object"},
                 "purge_after": {"$type": "string", "$lte": now}},
            ]},
            {"$or": [
                {"work_lease_expires_at": Bson::Null},
                {"work_lease_expires_at": {"$lte": now}},
            ]},
        ],
    })))
}

pub(in crate::store) fn retired_purge_due(sandbox: &Sandbox, now: &str) -> bool {
    use mongodb::bson::DateTime;

    retained_retirement(sandbox).is_some()
        && sandbox
            .purge_after
            .as_deref()
            .and_then(|at| DateTime::parse_rfc3339_str(at).ok())
            .zip(DateTime::parse_rfc3339_str(now).ok())
            .is_some_and(|(deadline, now)| deadline <= now)
}

pub(in crate::store) fn sandbox_work_acquisition(
    sandbox: &Sandbox,
    expires_at: &str,
) -> Result<Document, SandboxStoreError> {
    use super::super::{sandbox_mongo::record_bson, work_claim_authority};

    let retirement = retained_retirement(sandbox);
    let lease = retirement
        .or_else(|| sandbox.in_flight_operation())
        .ok_or(SandboxStoreError::Conflict)?;
    let mut eligibility = work_claim_authority::eligible(expires_at)?;
    // Numbered operations and settled retirements are independently discoverable.
    // The ordinary-work projection reflects claims already acquired.
    eligibility.remove("work_pending");
    let mut identity = doc! {
        "status": sandbox.status.as_str(),
        "op_lease": record_bson(lease).map_err(SandboxStoreError::Corrupt)?,
    };
    if retirement.is_some() {
        let deadline = sandbox
            .purge_after
            .as_deref()
            .and_then(|at| mongodb::bson::DateTime::parse_rfc3339_str(at).ok())
            .ok_or(SandboxStoreError::Conflict)?;
        identity.extend(doc! {
            "purge_after": sandbox.purge_after.as_deref(),
            "retirement_seal.receipt": { "$type": "object" },
            "$expr": { "$lte": [deadline, "$$NOW"] },
        });
    }
    Ok(doc! { "$and": [eligibility, identity] })
}

fn retained_retirement(sandbox: &Sandbox) -> Option<&ActiveOpLease> {
    sandbox.operation_lease().filter(|lease| {
        sandbox.status == SandboxStatus::Retired && lease.op_kind == MajorOpKind::RetireSandbox
    })
}

/// Prove the retained operation and its finality in the deletion transaction.
pub(in crate::store) async fn retired_sandbox_is_purgeable(
    store: &MongoSandboxStore,
    session: &mut mongodb::ClientSession,
    sandbox: &Sandbox,
    now: &str,
) -> Result<bool, crate::store::sandbox_transactions::ApplyError> {
    use crate::sandbox::native_retire::RetireTarget;
    use crate::store::sandbox_transactions::atomic_retire::retirement_allows_removal;
    use layer2_core::sandbox_usage::Allocation;

    if sandbox.retirement_archive_pending()
        || sandbox.runtime.is_some()
        || !sandbox.credential.revoke_debt.is_empty()
        || Allocation::from_sandbox(sandbox) != Allocation::default()
    {
        return Ok(false);
    }
    let Some(lease) = retained_retirement(sandbox) else {
        return Ok(false);
    };
    let target = RetireTarget {
        sandbox_id: &sandbox.id,
        owner: &sandbox.owner,
        op_id: &lease.op_id,
        write_fence: lease.op_fence,
    };
    retirement_allows_removal(store, session, &target, Some(now)).await
}

pub(crate) type DueKey = (i64, SandboxId);

#[derive(serde::Deserialize)]
pub(crate) struct SealedRetirement {
    #[serde(rename = "_id")]
    pub(crate) sandbox_id: SandboxId,
    pub(crate) owner: SubjectId,
    pub(crate) shard_id: u16,
    pub(crate) op_lease: layer2_core::sandbox::lifecycle::ActiveOpLease,
}

impl MongoSandboxStore {
    pub(crate) async fn due_sealed_retirements(
        &self,
        scope: &WorkScope<'_>,
        after: Option<&ScopedCursor<SandboxId>>,
        limit: u16,
    ) -> Result<Vec<SealedRetirement>, SandboxStoreError> {
        self.scoped_retirements(
            scope,
            after,
            limit,
            doc! {
                "status": "retiring",
                "$or": [
                    {"retirement_seal.receipt": {"$type": "object"}},
                    {"$expr": {"$and": [
                        {"$eq": [{"$type": "$operator_retirement_admission"}, "object"]},
                        {"$eq": [{"$type": "$op_lease.op_id"}, "string"]},
                        {"$in": [{"$type": "$op_lease.op_fence"}, ["int", "long"]]},
                        {"$in": [{"$type": "$operator_retirement_admission.op_fence"}, ["int", "long"]]},
                        {"$eq": ["$operator_retirement_admission.op_id", "$op_lease.op_id"]},
                        {"$eq": ["$operator_retirement_admission.op_fence", "$op_lease.op_fence"]},
                    ]}},
                ],
            },
        )
        .await
    }

    pub(crate) async fn due_retired_purges(
        &self,
        scope: &WorkScope<'_>,
        after: Option<&ScopedCursor<SandboxId>>,
        limit: u16,
        now: &str,
    ) -> Result<Vec<SealedRetirement>, SandboxStoreError> {
        self.scoped_retirements(
            scope,
            after,
            limit,
            doc! {
                "status": "retired",
                "retirement_seal.receipt": {"$type": "object"},
                "purge_after": {"$type": "string", "$lte": now},
                "work_ready_at": {"$lte": now},
                "$or": [
                    {"work_lease_expires_at": Bson::Null},
                    {"work_lease_expires_at": {"$lte": now}},
                ],
                "ledger_maintenance": {"$exists": false},
            },
        )
        .await
    }

    async fn scoped_retirements(
        &self,
        scope: &WorkScope<'_>,
        after: Option<&ScopedCursor<SandboxId>>,
        limit: u16,
        mut filter: Document,
    ) -> Result<Vec<SealedRetirement>, SandboxStoreError> {
        if limit == 0
            || limit > MAX_PAGE_SIZE
            || after.is_some_and(|cursor| !scope.accepts_cursor(cursor))
        {
            return Err(SandboxStoreError::InvalidPage);
        }
        if scope.buckets.is_empty() {
            return Ok(Vec::new());
        }
        filter.extend(doc! {
            "shard_id": { "$in": scope.buckets.iter().copied().map(i32::from).collect::<Vec<_>>() },
            "op_lease.op_kind": "retire_sandbox",
        });
        if let Some(cursor) = after {
            filter.insert("_id", doc! { "$gt": cursor.after.as_str() });
        }
        self.sandboxes
            .clone_with_type::<SealedRetirement>()
            .find(super::super::sandbox_quarantine::exclude(filter))
            .projection(doc! { "_id": 1, "owner": 1, "shard_id": 1, "op_lease": 1 })
            .sort(doc! { "_id": 1 })
            .limit(i64::from(limit))
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .try_collect()
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))
    }

    pub(crate) async fn due_sandbox_operations(
        &self,
        scope: &WorkScope<'_>,
        now_ms: i64,
        after: Option<&ScopedCursor<DueKey>>,
        limit: u16,
    ) -> Result<DuePage<SandboxId, DueKey>, SandboxStoreError> {
        if limit == 0
            || limit > MAX_PAGE_SIZE
            || after.is_some_and(|cursor| !scope.accepts_cursor(cursor))
        {
            return Err(SandboxStoreError::InvalidPage);
        }
        if scope.buckets.is_empty() {
            return Ok(DuePage {
                candidates: Vec::new(),
                next: None,
            });
        }
        let mut predicates = vec![
            doc! { "shard_id": { "$in": scope.buckets.iter().copied().map(i32::from).collect::<Vec<_>>() } },
            doc! { "status": { "$in": ["provisioning", "pausing", "reviving", "rotating"] } },
            doc! { "op_lease.phase": { "$in": ["executing", "fencing_rollback"] } },
            doc! { "$or": [
                { "op_retry_at_ms": null },
                { "op_retry_at_ms": { "$lte": now_ms } },
            ] },
            doc! { "$or": [
                { "op_lease.owner_member": scope.member_instance_id },
                { "op_lease.lease_until_ms": { "$lte": now_ms } },
            ] },
        ];
        if let Some(cursor) = after {
            predicates.push(doc! { "$or": [
                { "op_lease.lease_until_ms": { "$gt": cursor.after.0 } },
                { "op_lease.lease_until_ms": cursor.after.0,
                  "_id": { "$gt": cursor.after.1.as_str() } },
            ] });
        }
        let rows: Vec<Document> = self
            .sandboxes
            .find(doc! { "$and": predicates })
            .projection(doc! { "_id": 1, "op_lease.lease_until_ms": 1, "shard_id": 1 })
            .sort(doc! { "op_lease.lease_until_ms": 1, "_id": 1 })
            .limit(i64::from(limit) + 1)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .try_collect()
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let has_next = rows.len() > usize::from(limit);
        let mut candidates = Vec::with_capacity(rows.len().min(usize::from(limit)));
        let mut next = None;
        for row in rows.into_iter().take(usize::from(limit)) {
            let invalid = |_| SandboxStoreError::Corrupt("invalid Sandbox work candidate".into());
            let id = SandboxId(row.get_str("_id").map_err(invalid)?.to_owned());
            let shard_id = match row.get("shard_id") {
                Some(Bson::Int32(value)) => u16::try_from(*value).ok(),
                Some(Bson::Int64(value)) => u16::try_from(*value).ok(),
                _ => None,
            }
            .filter(|shard| *shard == sandbox_shard_id(id.as_str()))
            .ok_or_else(|| SandboxStoreError::Corrupt("invalid Sandbox shard".into()))?;
            let lease_until = row
                .get_document("op_lease")
                .map_err(invalid)?
                .get_i64("lease_until_ms")
                .map_err(invalid)?;
            candidates.push(ScopedCandidate {
                id: id.clone(),
                sandbox_id: id.clone(),
                shard_id,
                placement_revision: scope.placement_revision,
            });
            if has_next {
                next = Some(ScopedCursor {
                    placement_revision: scope.placement_revision,
                    after: (lease_until, id),
                });
            }
        }
        Ok(DuePage { candidates, next })
    }

    pub(crate) async fn due_credential_deliveries(
        &self,
        scope: &WorkScope<'_>,
        after: Option<&SandboxId>,
        limit: u16,
    ) -> Result<Vec<(Sandbox, u64)>, SandboxStoreError> {
        if scope.buckets.is_empty() {
            return Ok(Vec::new());
        }
        let rotation_age =
            i64::try_from(CREDENTIAL_ROTATION_AGE.as_millis()).map_err(discovery_unavailable)?;
        let expiry_margin =
            i64::try_from(CREDENTIAL_EXPIRY_MARGIN.as_millis()).map_err(discovery_unavailable)?;
        let mut filter = doc! {
            "status": "active",
            "shard_id": { "$in": scope.buckets.iter().copied().map(i32::from).collect::<Vec<_>>() },
            "$expr": { "$and": [
                { "$or": [
                    { "$eq": [{ "$type": "$record.credential.pending" }, "object"] },
                    { "$and": [
                        { "$in": [{ "$ifNull": ["$record.credential.source.kind", "managed"] }, ["managed", "managed_connection"]] },
                        { "$or": [
                            { "$gt": [{ "$size": { "$ifNull": ["$record.credential.revoke_debt", []] } }, 0_i64] },
                            { "$lte": [
                                { "$convert": { "input": "$record.credential.current.issued_at", "to": "date", "onError": "$$NOW", "onNull": "$$NOW" } },
                                { "$subtract": ["$$NOW", rotation_age] },
                            ] },
                            { "$lte": [
                                { "$convert": { "input": "$record.credential.current.expires_at", "to": "date", "onError": "$$NOW", "onNull": "$$NOW" } },
                                { "$add": ["$$NOW", expiry_margin] },
                            ] },
                            { "$gte": [
                                { "$ifNull": ["$record.credential.service_scope.credential_generation_floor", { "$ifNull": [{ "$arrayElemAt": ["$record.credential.service_grants.credential_generation_floor", -1_i64] }, 0_i64] }] },
                                { "$ifNull": ["$record.credential.current.generation", 1_i64] },
                            ] },
                        ] },
                    ] },
                ] },
                { "$or": [
                    { "$in": [{ "$type": "$owner_epoch" }, ["missing", "null"]] },
                    { "$and": [
                        { "$in": [{ "$type": "$owner_epoch" }, ["int", "long"]] },
                        { "$gt": ["$owner_epoch", 0_i64] },
                    ] },
                ] },
                { "$lte": [
                    { "$ifNull": ["$credential_maintenance.lease_until_ms", 0_i64] },
                    { "$toLong": "$$NOW" },
                ] },
            ] },
        };
        if let Some(after) = after {
            filter.insert("_id", doc! { "$gt": after.as_str() });
        }
        let rows: Vec<Document> = self
            .sandboxes
            .find(super::super::sandbox_quarantine::exclude(filter))
            .sort(doc! { "_id": 1 })
            .limit(i64::from(limit))
            .await
            .map_err(discovery_unavailable)?
            .try_collect()
            .await
            .map_err(discovery_unavailable)?;
        rows.into_iter()
            .map(|row| {
                let sandbox = super::super::sandboxes::read_sandbox(&row)?;
                let epoch = match row.get("owner_epoch") {
                    Some(Bson::Int64(epoch)) => *epoch,
                    Some(Bson::Int32(epoch)) => i64::from(*epoch),
                    None | Some(Bson::Null) => 0,
                    _ => return Err(SandboxStoreError::Conflict),
                };
                Ok((
                    sandbox,
                    u64::try_from(epoch).map_err(discovery_unavailable)?,
                ))
            })
            .collect()
    }
}

fn discovery_unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::sandbox_mongo_integration_tests::sandbox;

    #[test]
    fn retired_purge_acquisition_requires_the_retirement_lease_and_server_deadline() {
        let before = "2026-09-05T00:00:00Z";
        let due = "2026-09-05T00:01:00Z";
        let expires = "2026-09-05T00:02:00Z";
        let mut parent = sandbox("sbx_purge_acquisition");
        parent.status = SandboxStatus::Retired;
        parent.purge_after = Some(due.into());
        assert!(!retired_purge_due(&parent, due));
        assert!(matches!(
            sandbox_work_acquisition(&parent, expires),
            Err(SandboxStoreError::Conflict)
        ));

        let lease = ActiveOpLease::successor(
            None,
            "retirement".into(),
            MajorOpKind::RetireSandbox,
            "owner-member".into(),
            1,
        )
        .unwrap();
        parent.hydrate_operation_lease(Some(lease.clone()));
        assert!(!retired_purge_due(&parent, before));
        assert!(retired_purge_due(&parent, due));
        let filter = sandbox_work_acquisition(&parent, expires).unwrap();
        let predicates = filter.get_array("$and").unwrap();
        assert!(!predicates[0]
            .as_document()
            .unwrap()
            .contains_key("work_pending"));
        let identity = predicates[1].as_document().unwrap();
        assert_eq!(identity.get_str("purge_after").unwrap(), due);
        assert_eq!(
            identity.get("op_lease"),
            Some(&mongodb::bson::serialize_to_bson(&lease).unwrap())
        );
        assert_eq!(
            identity.get_document("$expr").unwrap(),
            &doc! {
                "$lte": [mongodb::bson::DateTime::parse_rfc3339_str(due).unwrap(), "$$NOW"],
            }
        );
    }
}
