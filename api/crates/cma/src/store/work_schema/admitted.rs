use super::*;
use crate::sandbox::worker::{
    credential_rotation::HISTORICAL_CREDENTIAL_WIRE_FENCE, CREDENTIAL_EXPIRY_MARGIN,
    CREDENTIAL_ROTATION_AGE,
};
use crate::store::MongoSandboxStore;
use futures_util::TryStreamExt as _;
use layer2_core::agent_ownership::{
    DuePage, ScopedCandidate, ScopedCursor, WorkScope, PROTOCOL_VERSION,
};
use layer2_core::sandbox::store::{SandboxStoreError, MAX_PAGE_SIZE};
use layer2_core::{sandbox_shard_id, SandboxId, SubjectId};

mod renewal;

const ACTIVE_RECEIVER_GRANT_MS: i64 = 3_000;

/// The Sandbox-owned effect an Active receiver grant authorizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ActiveReceiverPurpose {
    /// Credential delivery; reservable only while a delivery is due.
    CredentialDelivery,
    /// A Workspace mutation on the Active runtime.
    Workspace,
}

#[derive(Debug, serde::Deserialize)]
pub(crate) struct ActiveCredentialReceiverGrant {
    pub(crate) owner_epoch: u64,
    pub(crate) write_fence: u64,
    pub(crate) server_now_ms: i64,
    pub(crate) expires_at_ms: i64,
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
        let mut ownership = vec![
            doc! { "op_lease.owner_member": scope.member_instance_id },
            doc! { "op_lease.lease_until_ms": { "$lte": now_ms } },
        ];
        if let Ok(dead) = crate::store::sandbox_transactions::MongoSandboxPhases::terminated_candidate_owners(self, scope, now_ms).await {
            if !dead.is_empty() { ownership.push(doc! { "op_lease.owner_member": { "$in": dead } }); }
        }
        let mut predicates = vec![
            doc! { "shard_id": { "$in": scope.buckets.iter().copied().map(i32::from).collect::<Vec<_>>() } },
            doc! { "status": { "$in": ["provisioning", "pausing", "reviving", "rotating"] } },
            doc! { "op_lease.phase": { "$in": ["executing", "fencing_rollback"] } },
            doc! { "$or": [{ "op_retry_at_ms": null }, { "op_retry_at_ms": { "$lte": now_ms } }] },
            doc! { "$or": ownership },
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
        let mut filter = doc! {
            "status": "active",
            "shard_id": { "$in": scope.buckets.iter().copied().map(i32::from).collect::<Vec<_>>() },
            "$expr": { "$and": [
                credential_delivery_due()?,
                { "$or": [
                    { "$in": [{ "$type": "$owner_epoch" }, ["missing", "null"]] },
                    { "$and": [
                        { "$in": [{ "$type": "$owner_epoch" }, ["int", "long"]] },
                        { "$gt": ["$owner_epoch", 0_i64] },
                    ] },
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

    /// Reserve receiver authority against the exact Active credential snapshot.
    /// A lost acknowledgement can be recovered only by a matching majority read.
    pub(crate) async fn reserve_active_credential_receiver(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
        observed_epoch: u64,
        purpose: ActiveReceiverPurpose,
    ) -> Result<Option<ActiveCredentialReceiverGrant>, SandboxStoreError> {
        let Some((mut filter, generation, fence)) =
            active_receiver_snapshot(scope, sandbox, purpose)?
        else {
            return Ok(None);
        };
        if observed_epoch > 0 {
            if let Some(grant) = self
                .read_active_credential_receiver(scope, sandbox, observed_epoch, purpose)
                .await?
            {
                if grant.expires_at_ms - grant.server_now_ms > ACTIVE_RECEIVER_GRANT_MS / 2 {
                    return Ok(Some(grant));
                }
                if let Some(renewed) = self
                    .renew_active_receiver(scope, sandbox, observed_epoch, purpose)
                    .await?
                {
                    return Ok(Some(renewed));
                }
            }
        }
        let epoch = observed_epoch
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        let epoch_bson =
            signed(epoch, "Active receiver epoch").map_err(SandboxStoreError::Corrupt)?;
        let observed = if observed_epoch == 0 {
            doc! { "$in": [{ "$type": "$owner_epoch" }, ["missing", "null"]] }
        } else {
            doc! { "$and": [
                exact_integer("$owner_epoch"),
                { "$eq": ["$owner_epoch",
                    signed(observed_epoch, "observed receiver epoch").map_err(SandboxStoreError::Corrupt)?,
                ] },
            ] }
        };
        filter.insert("$and", [doc! { "$expr": { "$and": [
            observed,
            { "$or": [
                { "$in": [{ "$type": "$active_credential_receiver" }, ["missing", "null"]] },
                { "$and": [
                    { "$eq": [{ "$type": "$active_credential_receiver" }, "object"] },
                    { "$eq": [{ "$type": "$active_credential_receiver.member" }, "string"] },
                    exact_integer("$active_credential_receiver.epoch"),
                    exact_integer("$active_credential_receiver.expires_at_ms"),
                    { "$lte": ["$active_credential_receiver.expires_at_ms", { "$toLong": "$$NOW" }] },
                ] },
            ] },
        ] } }]);
        let write = self.sandboxes.update_one(filter, vec![doc! { "$set": {
            "owner_epoch": epoch_bson,
            "runtime_generation": generation,
            "active_credential_receiver": {
                "member": { "$literal": scope.member_instance_id },
                "epoch": epoch_bson,
                "revision": "$revision",
                "write_fence": fence,
                "runtime": "$record.runtime",
                "lease": { "$ifNull": ["$op_lease", null] },
                "expires_at_ms": { "$add": [{ "$toLong": "$$NOW" }, ACTIVE_RECEIVER_GRANT_MS] },
            },
        } }]).await;

        match self
            .read_active_credential_receiver(scope, sandbox, epoch, purpose)
            .await?
        {
            Some(grant) => Ok(Some(grant)),
            None => write.map(|_| None).map_err(discovery_unavailable),
        }
    }

    /// Prove the exact committed member, epoch, runtime and parent fence with a
    /// fresh majority read. This never extends or reserves a grant.
    pub(crate) async fn read_active_credential_receiver(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
        epoch: u64,
        purpose: ActiveReceiverPurpose,
    ) -> Result<Option<ActiveCredentialReceiverGrant>, SandboxStoreError> {
        let Some(filter) = live_receiver_filter(scope, sandbox, epoch, purpose)? else {
            return Ok(None);
        };
        self.sandboxes
            .aggregate([
                doc! { "$match": filter },
                doc! { "$project": {
                    "_id": 0,
                    "owner_epoch": 1,
                    "write_fence": "$active_credential_receiver.write_fence",
                    "server_now_ms": { "$toLong": "$$NOW" },
                    "expires_at_ms": "$active_credential_receiver.expires_at_ms",
                } },
            ])
            .with_type::<ActiveCredentialReceiverGrant>()
            .await
            .map_err(discovery_unavailable)?
            .try_next()
            .await
            .map_err(discovery_unavailable)
    }

    /// The Sandbox's committed receiver epoch, zero before one was established.
    /// An Active receiver reservation must observe this exact value.
    pub(crate) async fn active_receiver_epoch(
        &self,
        sandbox: &SandboxId,
    ) -> Result<u64, SandboxStoreError> {
        let row = self
            .sandboxes
            .find_one(doc! { "_id": sandbox.as_str() })
            .projection(doc! { "_id": 0, "owner_epoch": 1 })
            .await
            .map_err(discovery_unavailable)?;
        let epoch = match row.as_ref().and_then(|row| row.get("owner_epoch")) {
            None | Some(Bson::Null) => 0,
            Some(Bson::Int64(epoch)) => *epoch,
            Some(Bson::Int32(epoch)) => i64::from(*epoch),
            _ => return Err(SandboxStoreError::Conflict),
        };
        u64::try_from(epoch).map_err(|_| SandboxStoreError::Conflict)
    }
}

/// The exact live grant of `epoch` held by this member on the unchanged
/// Active snapshot: its parent revision, runtime, credential and fence.
fn live_receiver_filter(
    scope: &WorkScope<'_>,
    sandbox: &Sandbox,
    epoch: u64,
    purpose: ActiveReceiverPurpose,
) -> Result<Option<Document>, SandboxStoreError> {
    let Some((mut filter, generation, fence)) = active_receiver_snapshot(scope, sandbox, purpose)?
    else {
        return Ok(None);
    };
    if epoch == 0 {
        return Ok(None);
    }
    let epoch = signed(epoch, "Active receiver epoch").map_err(SandboxStoreError::Corrupt)?;
    filter.insert("runtime_generation", generation);
    filter.insert("owner_epoch", epoch);
    filter.insert("active_credential_receiver.epoch", epoch);
    filter.insert(
        "active_credential_receiver.member",
        scope.member_instance_id,
    );
    filter.insert("active_credential_receiver.write_fence", fence);
    filter.insert(
        "$and",
        [doc! { "$expr": { "$and": [
            { "$eq": [{ "$type": "$active_credential_receiver" }, "object"] },
            { "$eq": [{ "$type": "$active_credential_receiver.member" }, "string"] },
            exact_integer("$owner_epoch"),
            exact_integer("$runtime_generation"),
            exact_integer("$active_credential_receiver.epoch"),
            exact_integer("$active_credential_receiver.write_fence"),
            exact_integer("$active_credential_receiver.expires_at_ms"),
            { "$eq": ["$active_credential_receiver.revision", "$revision"] },
            { "$eq": ["$active_credential_receiver.runtime", "$record.runtime"] },
            { "$eq": ["$active_credential_receiver.lease", { "$ifNull": ["$op_lease", null] }] },
            { "$gt": ["$active_credential_receiver.expires_at_ms", { "$toLong": "$$NOW" }] },
        ] } }],
    );
    Ok(Some(filter))
}

fn active_receiver_snapshot(
    scope: &WorkScope<'_>,
    sandbox: &Sandbox,
    purpose: ActiveReceiverPurpose,
) -> Result<Option<(Document, i64, i64)>, SandboxStoreError> {
    let shard = sandbox_shard_id(sandbox.id.as_str());
    if sandbox.status != SandboxStatus::Active
        || scope.protocol != PROTOCOL_VERSION
        || scope.member_instance_id.is_empty()
        || scope.buckets.binary_search(&shard).is_err()
    {
        return Ok(None);
    }
    let Some(runtime) = sandbox.runtime.as_ref() else {
        return Ok(None);
    };
    let Some(generation) = runtime
        .provision_generation
        .filter(|generation| *generation > 0)
    else {
        return Ok(None);
    };
    if runtime.runtime_id.is_empty() || runtime.boot_id.as_deref().is_none_or(str::is_empty) {
        return Ok(None);
    }
    let generation =
        signed(generation, "Active receiver generation").map_err(SandboxStoreError::Corrupt)?;
    let lease = sandbox.operation_lease();
    let fence = signed(
        lease.map_or(HISTORICAL_CREDENTIAL_WIRE_FENCE, |lease| lease.op_fence),
        "Active receiver write fence",
    )
    .map_err(SandboxStoreError::Corrupt)?;
    let lease_match = if let Some(lease) = lease {
        mongodb::bson::serialize_to_bson(lease)
            .map(|lease| doc! { "$eq": ["$op_lease", { "$literal": lease }] })
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?
    } else {
        doc! { "$in": [{ "$type": "$op_lease" }, ["missing", "null"]] }
    };
    let runtime = mongodb::bson::serialize_to_document(runtime)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let credential = mongodb::bson::serialize_to_document(&sandbox.credential)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let filter = super::super::sandbox_quarantine::exclude(doc! {
        "_id": sandbox.id.as_str(),
        "owner": sandbox.owner.as_str(),
        "status": "active",
        "revision": signed(sandbox.revision, "Active receiver revision").map_err(SandboxStoreError::Corrupt)?,
        "shard_id": i32::from(shard),
        "$expr": { "$and": [
            lease_match,
            { "$eq": [{ "$ifNull": ["$runtime_generation", generation] }, generation] },
            { "$eq": ["$record.runtime", { "$literal": runtime }] },
            { "$eq": ["$record.credential", { "$literal": credential }] },
            match purpose {
                ActiveReceiverPurpose::CredentialDelivery => credential_delivery_due()?,
                ActiveReceiverPurpose::Workspace => doc! { "$literal": true },
            },
        ] },
    });
    Ok(Some((filter, generation, fence)))
}

fn credential_delivery_due() -> Result<Document, SandboxStoreError> {
    let rotation_age =
        i64::try_from(CREDENTIAL_ROTATION_AGE.as_millis()).map_err(discovery_unavailable)?;
    let expiry_margin =
        i64::try_from(CREDENTIAL_EXPIRY_MARGIN.as_millis()).map_err(discovery_unavailable)?;
    Ok(doc! { "$and": [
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
        { "$lte": [
            { "$ifNull": ["$credential_maintenance.lease_until_ms", 0_i64] },
            { "$toLong": "$$NOW" },
        ] },
    ] })
}

fn discovery_unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
