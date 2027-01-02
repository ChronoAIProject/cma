//! Discover due Sandbox work and reserve the Active receiver of one Sandbox.
use std::future::Future;
use std::time::Duration;

use cma_sandbox_domain::placement::{DuePage, ScopedCandidate, ScopedCursor, WorkScope};
use futures_util::TryStreamExt as _;
use layer2_core::agent_ownership::PROTOCOL_VERSION;
use layer2_core::sandbox::store::{SandboxStoreError, MAX_PAGE_SIZE};
use layer2_core::sandbox::Sandbox;
use layer2_core::{sandbox_shard_id, SandboxId};
use mongodb::bson::{doc, Bson, Document};

use super::active_receiver_renewal::rules::{receiver_epoch, ReceiverEpoch};
use super::active_receiver_renewal::{
    self, ActiveCredentialReceiverGrant, ACTIVE_RECEIVER_GRANT_MS,
};
use super::numbered_phase::exact_integer;
use super::settled_rollback::bson_i64;
use crate::sealed_retirement_discovery::rules::{retirement_page_mode, RetirementPageMode};
use crate::worktrees::rules::{finish_page, page_read_limit};
use crate::{sandbox_storage::signed, CoreStore};

pub mod rules;
pub use rules::ActiveReceiverPurpose;
use rules::{
    delivery_plan, grant_is_fresh, next_receiver_epoch, observed_epoch, receiver_fence,
    receiver_generation, renewal_reasons, requires_due_delivery, row_shard_is_current,
    takeover_plan, DeliveryReason, ObservedEpoch, ReceiverEvidence, ReceiverForm, ReceiverRuntime,
    RenewalReason, StoredEpoch,
};

pub type DueKey = (i64, SandboxId);

/// The application's credential ages, unnumbered fence and row readers.
#[derive(Clone, Copy)]
pub struct ReceiverSettings {
    pub rotation_age: Duration,
    pub expiry_margin: Duration,
    pub unnumbered_fence: u64,
    pub exclude_quarantined: fn(Document) -> Document,
    pub read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
}

impl CoreStore {
    // formal: core — Page the due operations of the owned shards by lease end and identity. | MongoDB cursor and BSON Document | Refuse a wrong page or an outdated cursor, require a successful actual terminated-owner read before scanning, read one extra row and check the shard of every row. Also decided by sealed_retirement_discovery::rules::retirement_page_mode, cma_sandbox_domain::placement::WorkScope::accepts_cursor, worktrees::rules::page_read_limit, worktrees::rules::finish_page, work_schema::active_receiver::rules::row_shard_is_current. | work_schema::active_receiver::rules::terminated_owner_roster
    pub async fn due_sandbox_operations(
        &self,
        scope: &WorkScope<'_>,
        now_ms: i64,
        after: Option<&ScopedCursor<DueKey>>,
        limit: u16,
        terminated_owners: impl Future<Output = Result<Vec<String>, SandboxStoreError>>,
    ) -> Result<DuePage<SandboxId, DueKey>, SandboxStoreError> {
        let cursor_current = after.is_none_or(|cursor| scope.accepts_cursor(cursor));
        match retirement_page_mode(
            limit,
            MAX_PAGE_SIZE,
            cursor_current,
            scope.buckets.is_empty(),
        ) {
            RetirementPageMode::Invalid => return Err(SandboxStoreError::InvalidPage),
            RetirementPageMode::Empty => {
                return Ok(DuePage {
                    candidates: Vec::new(),
                    next: None,
                })
            }
            RetirementPageMode::Scan => {}
        }
        let read_limit =
            page_read_limit(limit, MAX_PAGE_SIZE).ok_or(SandboxStoreError::InvalidPage)?;
        let mut ownership = vec![
            doc! { "op_lease.owner_member": scope.member_instance_id },
            doc! { "op_lease.owner_member": "unclaimed" },
            doc! { "op_lease.lease_until_ms": { "$lte": now_ms } },
        ];
        if let Some(dead) = rules::terminated_owner_roster(terminated_owners.await)? {
            ownership.push(doc! { "op_lease.owner_member": { "$in": dead } });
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
            .sandboxes()
            .find(doc! { "$and": predicates })
            .projection(doc! { "_id": 1, "op_lease.lease_until_ms": 1, "shard_id": 1 })
            .sort(doc! { "op_lease.lease_until_ms": 1, "_id": 1 })
            .limit(read_limit)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .try_collect()
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let (rows, continuation) = finish_page(rows, limit);
        let mut candidates = Vec::with_capacity(rows.len());
        let mut next = None;
        for (index, row) in rows.into_iter().enumerate() {
            let invalid = |_| SandboxStoreError::Corrupt("invalid Sandbox work candidate".into());
            let id = SandboxId(row.get_str("_id").map_err(invalid)?.to_owned());
            let shard_id = sandbox_shard_id(id.as_str());
            if !row_shard_is_current(bson_i64(&row, "shard_id"), shard_id) {
                return Err(SandboxStoreError::Corrupt("invalid Sandbox shard".into()));
            }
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
            if continuation == Some(index) {
                next = Some(ScopedCursor {
                    placement_revision: scope.placement_revision,
                    after: (lease_until, id),
                });
            }
        }
        Ok(DuePage { candidates, next })
    }

    // formal: core — Page the Active Sandboxes of the owned shards with a due credential delivery. | MongoDB cursor and BSON Document | Exclude quarantined rows and return each row with its observed receiver epoch. | work_schema::active_receiver::rules::observed_epoch
    pub async fn due_credential_deliveries(
        &self,
        scope: &WorkScope<'_>,
        after: Option<&SandboxId>,
        limit: u16,
        settings: &ReceiverSettings,
    ) -> Result<Vec<(Sandbox, u64)>, SandboxStoreError> {
        if scope.buckets.is_empty() {
            return Ok(Vec::new());
        }
        let mut filter = doc! {
            "status": "active",
            "shard_id": { "$in": scope.buckets.iter().copied().map(i32::from).collect::<Vec<_>>() },
            "$expr": { "$and": [
                credential_delivery_due(settings.rotation_age, settings.expiry_margin)?,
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
            .sandboxes()
            .find((settings.exclude_quarantined)(filter))
            .sort(doc! { "_id": 1 })
            .limit(i64::from(limit))
            .await
            .map_err(discovery_unavailable)?
            .try_collect()
            .await
            .map_err(discovery_unavailable)?;
        let mut due = Vec::with_capacity(rows.len());
        for row in rows {
            let sandbox = (settings.read_sandbox)(&row)?;
            match stored_epoch(Some(&row)) {
                ObservedEpoch::Known(epoch) => due.push((sandbox, epoch)),
                ObservedEpoch::Negative => {
                    return Err(discovery_unavailable(
                        "out of range integral type conversion attempted",
                    ));
                }
                ObservedEpoch::Malformed => return Err(SandboxStoreError::Conflict),
            }
        }
        Ok(due)
    }

    /// Reserve receiver authority against the exact Active credential snapshot.
    /// A lost acknowledgement can be recovered only by a matching majority read.
    // formal: core — Keep a fresh grant, renew an older one or reserve the next epoch. | MongoDB driver and live grant | Reserve only over an absent, expired or replaced receiver and report only a grant that a majority read shows. Also decided by work_schema::active_receiver::rules::next_receiver_epoch, work_schema::active_receiver::rules::takeover_plan, work_schema::active_receiver_renewal::rules::receiver_epoch. | work_schema::active_receiver::rules::grant_is_fresh
    pub async fn reserve_active_credential_receiver(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
        observed_epoch: u64,
        purpose: ActiveReceiverPurpose,
        settings: &ReceiverSettings,
    ) -> Result<Option<ActiveCredentialReceiverGrant>, SandboxStoreError> {
        let Some((mut filter, generation, fence)) =
            active_receiver_snapshot(scope, sandbox, purpose, settings)?
        else {
            return Ok(None);
        };
        let observed = receiver_epoch(observed_epoch);
        if !matches!(observed, ReceiverEpoch::Unowned) {
            if let Some(grant) = self
                .read_active_credential_receiver(scope, sandbox, observed_epoch, purpose, settings)
                .await?
            {
                if grant_is_fresh(
                    grant.expires_at_ms,
                    grant.server_now_ms,
                    ACTIVE_RECEIVER_GRANT_MS,
                ) {
                    return Ok(Some(grant));
                }
                if let Some(renewed) = self
                    .renew_active_receiver(scope, sandbox, observed_epoch, purpose, settings)
                    .await?
                {
                    return Ok(Some(renewed));
                }
            }
        }
        let epoch = next_receiver_epoch(observed_epoch).ok_or(SandboxStoreError::Conflict)?;
        let epoch_bson =
            signed(epoch, "Active receiver epoch").map_err(SandboxStoreError::Corrupt)?;
        let observed = match observed {
            ReceiverEpoch::Unowned => {
                doc! { "$in": [{ "$type": "$owner_epoch" }, ["missing", "null"]] }
            }
            ReceiverEpoch::Stored(epoch) => doc! { "$and": [
                exact_integer("$owner_epoch"),
                { "$eq": ["$owner_epoch", epoch] },
            ] },
            ReceiverEpoch::OutOfRange => {
                return Err(SandboxStoreError::Corrupt(
                    "observed receiver epoch exceeds the BSON integer range".into(),
                ))
            }
        };
        filter.insert(
            "$and",
            [doc! { "$expr": { "$and": [
                observed,
                replaceable_receiver(),
            ] } }],
        );
        let write = self.sandboxes().update_one(filter, vec![doc! { "$set": {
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
            .read_active_credential_receiver(scope, sandbox, epoch, purpose, settings)
            .await?
        {
            Some(grant) => Ok(Some(grant)),
            None => write.map(|_| None).map_err(discovery_unavailable),
        }
    }

    /// Prove the exact committed member, epoch, runtime and parent fence with a
    /// fresh majority read. This never extends or reserves a grant.
    // formal: core — Read the exact live grant of one epoch. | MongoDB majority read | Read nothing for a member or Sandbox that does not qualify. | work_schema::active_receiver::rules::receiver_generation
    pub async fn read_active_credential_receiver(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
        epoch: u64,
        purpose: ActiveReceiverPurpose,
        settings: &ReceiverSettings,
    ) -> Result<Option<ActiveCredentialReceiverGrant>, SandboxStoreError> {
        let Some(filter) = live_receiver_filter(scope, sandbox, epoch, purpose, settings)? else {
            return Ok(None);
        };
        self.sandboxes()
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

    /// Extend the live grant of `epoch` and read an uncertain write back.
    // formal: core — Extend the live grant of one epoch. | MongoDB driver and live grant | Lend the exact live filter and the majority read to the proved renewal. Also decided by work_schema::active_receiver_renewal::rules::receiver_write. | work_schema::active_receiver::rules::receiver_generation
    pub async fn renew_active_receiver(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
        epoch: u64,
        purpose: ActiveReceiverPurpose,
        settings: &ReceiverSettings,
    ) -> Result<Option<ActiveCredentialReceiverGrant>, SandboxStoreError> {
        let filter = live_receiver_filter(scope, sandbox, epoch, purpose, settings)?;
        active_receiver_renewal::renew_active_receiver(&self.sandboxes(), filter, epoch, || {
            self.read_active_credential_receiver(scope, sandbox, epoch, purpose, settings)
        })
        .await
    }

    /// The Sandbox's committed receiver epoch, zero before one was established.
    /// An Active receiver reservation must observe this exact value.
    // formal: core — Read the committed receiver epoch. | MongoDB read | Report 0 before the first receiver and refuse an epoch that is negative or not an integer. | work_schema::active_receiver::rules::observed_epoch
    pub async fn active_receiver_epoch(
        &self,
        sandbox: &SandboxId,
    ) -> Result<u64, SandboxStoreError> {
        let row = self
            .sandboxes()
            .find_one(doc! { "_id": sandbox.as_str() })
            .projection(doc! { "_id": 0, "owner_epoch": 1 })
            .await
            .map_err(discovery_unavailable)?;
        match stored_epoch(row.as_ref()) {
            ObservedEpoch::Known(epoch) => Ok(epoch),
            ObservedEpoch::Negative | ObservedEpoch::Malformed => Err(SandboxStoreError::Conflict),
        }
    }
}

// formal: core — Read a receiver epoch in either stored integer width. | BSON Document | Tell a missing or null field from one of another type. | work_schema::active_receiver::rules::observed_epoch
fn stored_epoch(row: Option<&Document>) -> ObservedEpoch {
    observed_epoch(
        match row.and_then(|row| Some((row, row.get("owner_epoch")?))) {
            None | Some((_, Bson::Null)) => StoredEpoch::Absent,
            Some((row, _)) => {
                bson_i64(row, "owner_epoch").map_or(StoredEpoch::Malformed, StoredEpoch::Integer)
            }
        },
    )
}

// formal: core — Select the live grant of this member and epoch. | BSON Document | Bind a credential delivery to its revision. Also decided by work_schema::active_receiver_renewal::rules::receiver_epoch. | work_schema::active_receiver::rules::requires_due_delivery
fn live_receiver_filter(
    scope: &WorkScope<'_>,
    sandbox: &Sandbox,
    epoch: u64,
    purpose: ActiveReceiverPurpose,
    settings: &ReceiverSettings,
) -> Result<Option<Document>, SandboxStoreError> {
    active_receiver_renewal::live_receiver_filter(
        active_receiver_snapshot(scope, sandbox, purpose, settings)?,
        scope.member_instance_id,
        epoch,
        requires_due_delivery(purpose),
    )
}

/// The rows that qualify for a grant, with their runtime generation and write fence.
// formal: core — Select the unchanged Active Sandbox of a qualified member. | BSON Document and Sandbox aggregate | Match the runtime, credential, lease, generation and, for a delivery, the exact revision. Also decided by cma_sandbox_domain::placement::WorkScope::accepts_placement, work_schema::active_receiver::rules::receiver_fence, work_schema::active_receiver::rules::requires_due_delivery. | work_schema::active_receiver::rules::receiver_generation
pub fn active_receiver_snapshot(
    scope: &WorkScope<'_>,
    sandbox: &Sandbox,
    purpose: ActiveReceiverPurpose,
    settings: &ReceiverSettings,
) -> Result<Option<(Document, i64, i64)>, SandboxStoreError> {
    let shard = sandbox_shard_id(sandbox.id.as_str());
    let generation = receiver_generation(ReceiverEvidence {
        status: sandbox.status,
        protocol: scope.protocol,
        current_protocol: PROTOCOL_VERSION,
        member: scope.member_instance_id,
        shard_is_owned: scope.accepts_placement(scope.placement_revision, shard, shard),
        runtime: sandbox.runtime.as_ref().map(|runtime| ReceiverRuntime {
            runtime: &runtime.runtime_id,
            generation: runtime.provision_generation,
            boot: runtime.boot_id.as_deref(),
        }),
    });
    let Some((generation, runtime)) = generation.zip(sandbox.runtime.as_ref()) else {
        return Ok(None);
    };
    let generation =
        signed(generation, "Active receiver generation").map_err(SandboxStoreError::Corrupt)?;
    let lease = sandbox.operation_lease();
    let fence = signed(
        receiver_fence(lease.map(|lease| lease.op_fence), settings.unnumbered_fence),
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
    let purpose_match = if requires_due_delivery(purpose) {
        doc! { "$and": [
            { "$eq": ["$revision", signed(sandbox.revision, "Active receiver revision").map_err(SandboxStoreError::Corrupt)?] },
            credential_delivery_due(settings.rotation_age, settings.expiry_margin)?,
        ] }
    } else {
        doc! { "$literal": true }
    };
    let filter = (settings.exclude_quarantined)(doc! {
        "_id": sandbox.id.as_str(),
        "owner": sandbox.owner.as_str(),
        "status": "active",
        "shard_id": i32::from(shard),
        "$expr": { "$and": [
            lease_match,
            { "$eq": [{ "$ifNull": ["$runtime_generation", generation] }, generation] },
            { "$eq": ["$record.runtime", { "$literal": runtime }] },
            { "$eq": ["$record.credential", { "$literal": credential }] },
            purpose_match,
        ] },
    });
    Ok(Some((filter, generation, fence)))
}

// formal: core — Select a row whose receiver a new reservation may replace. | BSON Document | Write the proved forms and compare the expiry with the server clock. | work_schema::active_receiver::rules::takeover_plan
pub fn replaceable_receiver() -> Document {
    let plan = takeover_plan();
    let form = |form| match form {
        ReceiverForm::Object => {
            doc! { "$eq": [{ "$type": "$active_credential_receiver" }, "object"] }
        }
        ReceiverForm::MemberText => {
            doc! { "$eq": [{ "$type": "$active_credential_receiver.member" }, "string"] }
        }
        ReceiverForm::EpochInteger => exact_integer("$active_credential_receiver.epoch"),
        ReceiverForm::ExpiryInteger => exact_integer("$active_credential_receiver.expires_at_ms"),
    };
    let mut replaceable = Vec::from(plan.forms.map(form));
    replaceable.push(doc! { "$or": [
        { (plan.ended_operator): ["$active_credential_receiver.expires_at_ms", { "$toLong": "$$NOW" }] },
        { "$ne": ["$active_credential_receiver.runtime", "$record.runtime"] },
    ] });
    doc! { "$or": [
        { "$in": [{ "$type": "$active_credential_receiver" }, plan.absent_types.to_vec()] },
        { "$and": replaceable },
    ] }
}

// formal: no decision — Ask with the server clock.
pub fn renewal_due() -> Document {
    renewal_due_at(Bson::Document(doc! { "$toLong": "$$NOW" }))
}

// formal: core — Select a credential whose renewal is not held at the supplied time. | BSON Document | Write each proved reason with its stored fields. | work_schema::active_receiver::rules::renewal_reasons
pub fn renewal_due_at(now: Bson) -> Document {
    let reason = |reason| match reason {
        RenewalReason::RetryReached => doc! { "$lte": [
            { "$ifNull": ["$credential_renewal.retry_at_ms", 0_i64] },
            now.clone(),
        ] },
        RenewalReason::GenerationChanged => doc! { "$ne": [
            "$credential_renewal.key_generation",
            "$record.credential.key_generation",
        ] },
        RenewalReason::FloorChanged => doc! { "$ne": [
            "$credential_renewal.scope_floor",
            { "$ifNull": [
                "$record.credential.service_scope.credential_generation_floor",
                { "$ifNull": [{ "$arrayElemAt": ["$record.credential.service_grants.credential_generation_floor", -1_i64] }, 0_i64] },
            ] },
        ] },
    };
    doc! { "$or": Vec::from(renewal_reasons().map(reason)) }
}

// formal: core — Select a credential whose delivery is due by the server clock. | BSON Document | Write the proved reasons with the supplied ages. A time that cannot be read counts as now. | work_schema::active_receiver::rules::delivery_plan
pub fn credential_delivery_due(
    rotation_age: Duration,
    expiry_margin: Duration,
) -> Result<Document, SandboxStoreError> {
    let plan = delivery_plan(
        i64::try_from(rotation_age.as_millis()).map_err(discovery_unavailable)?,
        i64::try_from(expiry_margin.as_millis()).map_err(discovery_unavailable)?,
    );
    let time = |path: &str| doc! { "$convert": { "input": path, "to": "date", "onError": "$$NOW", "onNull": "$$NOW" } };
    let reason = |reason| match reason {
        DeliveryReason::RevokeDebt => {
            doc! { "$gt": [{ "$size": { "$ifNull": ["$record.credential.revoke_debt", []] } }, 0_i64] }
        }
        DeliveryReason::IssuedBefore { age_ms } => doc! { "$lte": [
            time("$record.credential.current.issued_at"),
            { "$subtract": ["$$NOW", age_ms] },
        ] },
        DeliveryReason::ExpiresWithin { margin_ms } => doc! { "$lte": [
            time("$record.credential.current.expires_at"),
            { "$add": ["$$NOW", margin_ms] },
        ] },
        DeliveryReason::GenerationFloor => doc! { "$gte": [
            { "$ifNull": ["$record.credential.service_scope.credential_generation_floor", { "$ifNull": [{ "$arrayElemAt": ["$record.credential.service_grants.credential_generation_floor", -1_i64] }, 0_i64] }] },
            { "$ifNull": ["$record.credential.current.generation", 1_i64] },
        ] },
    };
    Ok(doc! { "$and": [
        { "$or": [
            { "$eq": [{ "$type": "$record.credential.pending" }, "object"] },
            { "$and": [
                { "$in": [{ "$ifNull": ["$record.credential.source.kind", plan.default_source] }, plan.managed_sources.to_vec()] },
                { "$or": Vec::from(plan.reasons.map(reason)) },
            ] },
        ] },
        renewal_due(),
        { "$lte": [
            { "$ifNull": ["$credential_maintenance.lease_until_ms", 0_i64] },
            { "$toLong": "$$NOW" },
        ] },
    ] })
}

// formal: no decision — Report a driver or conversion failure as unavailable.
fn discovery_unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
