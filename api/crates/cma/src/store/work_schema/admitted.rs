use super::*;
use crate::sandbox::worker::{CREDENTIAL_EXPIRY_MARGIN, CREDENTIAL_ROTATION_AGE};
use crate::store::MongoSandboxStore;
use futures_util::TryStreamExt as _;
use layer2_core::agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope};
use layer2_core::sandbox::store::{SandboxStoreError, MAX_PAGE_SIZE};
use layer2_core::{sandbox_shard_id, SandboxId, SubjectId};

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
        if limit == 0
            || limit > MAX_PAGE_SIZE
            || after.is_some_and(|cursor| !scope.accepts_cursor(cursor))
        {
            return Err(SandboxStoreError::InvalidPage);
        }
        if scope.buckets.is_empty() {
            return Ok(Vec::new());
        }
        let mut filter = doc! {
            "shard_id": { "$in": scope.buckets.iter().copied().map(i32::from).collect::<Vec<_>>() },
            "status": "retiring",
            "op_lease.op_kind": "retire_sandbox",
            "retirement_seal.receipt": { "$type": "object" },
        };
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
