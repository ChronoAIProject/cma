//! Retained ordinary-work envelope: old version-one readers and CAS writers fail closed.

use super::sandbox_mongo::signed;
use crate::sandbox::worker::fenced_timeout::{OperationContext, OperationResource};
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::store::{SandboxStoreError, WorkAuthorityProtocol};
use layer2_core::sandbox::SandboxStatus;
use layer2_core::{released_runtime::ReleasedLane, sandbox::Sandbox};
use mongodb::bson::{doc, Bson, Document};
use serde::de::DeserializeOwned;

pub(super) mod floor;

fn projected_runtime_generation(sandbox: &Sandbox) -> Result<Option<Bson>, SandboxStoreError> {
    let generation = match sandbox.status {
        SandboxStatus::Active => sandbox
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.provision_generation),
        SandboxStatus::Paused => Some(sandbox.lifecycle.runtime_generation_high_water),
        _ => return Ok(None),
    };
    generation
        .map(|value| super::sandbox_mongo::signed(value, "runtime_generation").map(Bson::Int64))
        .transpose()
        .map(|value| Some(value.unwrap_or(Bson::Null)))
        .map_err(SandboxStoreError::Corrupt)
}

pub(super) fn add_runtime_generation(
    sandbox: &Sandbox,
    document: &mut Document,
) -> Result<(), SandboxStoreError> {
    if let Some(generation) = projected_runtime_generation(sandbox)? {
        document.insert("runtime_generation", generation);
    }
    Ok(())
}

pub(super) fn runtime_generation_matches(
    sandbox: &Sandbox,
    document: &Document,
) -> Result<bool, SandboxStoreError> {
    Ok(
        match (
            projected_runtime_generation(sandbox)?,
            document.get("runtime_generation"),
        ) {
            // Older records remain readable during backfill. Generation-fenced
            // mutations require the scalar itself.
            (None, _) | (_, None) => true,
            (Some(Bson::Int64(expected)), Some(Bson::Int32(actual))) => {
                expected == i64::from(*actual)
            }
            (Some(expected), Some(actual)) => expected == *actual,
        },
    )
}

pub(super) fn hydrate_sandbox_operation(
    sandbox: &mut Sandbox,
    document: &Document,
) -> Result<(), SandboxStoreError> {
    let invalid = || SandboxStoreError::Corrupt("invalid Sandbox operation metadata".into());
    let lease = match document.get("op_lease") {
        None | Some(Bson::Null) => None,
        Some(value @ Bson::Document(_)) => {
            let lease: layer2_core::sandbox::lifecycle::ActiveOpLease =
                mongodb::bson::deserialize_from_bson(value.clone()).map_err(|_| invalid())?;
            if lease.op_id.is_empty()
                || lease.owner_member.is_empty()
                || lease.op_fence == 0
                || lease.originating_fence() == 0
                || lease.originating_fence() > lease.op_fence
            {
                return Err(invalid());
            }
            crate::sandbox::worker::execution::persisted_sandbox_status(lease.op_kind)
                .map_err(|_| invalid())?;
            Some(lease)
        }
        Some(_) => return Err(invalid()),
    };
    let pending = match document.get("pending_followup_update") {
        None | Some(Bson::Null) => None,
        Some(Bson::String(pin)) => Some(pin.clone()),
        Some(_) => return Err(invalid()),
    };
    sandbox.hydrate_operation_lease(lease);
    sandbox
        .hydrate_pending_followup_update(pending)
        .map_err(|_| invalid())
}

pub(super) fn sandbox_phase_filter(
    status: &str,
    ctx: &OperationContext,
    phase: OpExecPhase,
    require_lease: bool,
) -> Result<Document, SandboxStoreError> {
    if !matches!(&ctx.resource, OperationResource::Sandbox) {
        return Err(SandboxStoreError::InvalidTransaction(
            "expected a Sandbox operation",
        ));
    }
    let fence = signed(ctx.lease.op_fence, "op_fence").map_err(SandboxStoreError::Corrupt)?;
    let epoch = signed(ctx.owner_epoch, "owner_epoch").map_err(SandboxStoreError::Corrupt)?;
    let generation =
        signed(ctx.runtime_generation, "runtime_generation").map_err(SandboxStoreError::Corrupt)?;
    let invalid =
        |error: mongodb::bson::error::Error| SandboxStoreError::Corrupt(error.to_string());
    let mut filter = doc! {
        "_id": ctx.sandbox_id.as_str(),
        "shard_id": i32::from(layer2_core::sandbox_shard_id(ctx.sandbox_id.as_str())),
        "status": status,
        "op_lease.op_id": &ctx.lease.op_id,
        "op_lease.op_kind": mongodb::bson::serialize_to_bson(&ctx.lease.op_kind).map_err(invalid)?,
        "op_lease.op_fence": fence,
        "op_lease.deadline_at_ms": ctx.lease.deadline_at_ms,
        "op_lease.owner_member": &ctx.lease.owner_member,
        "op_lease.phase": mongodb::bson::serialize_to_bson(&phase).map_err(invalid)?,
        "owner_epoch": epoch,
        "runtime_generation": generation,
        "op_quiescence_target": mongodb::bson::serialize_to_bson(&ctx.quiescence_target).map_err(invalid)?,
        "op_attempt": if ctx.attempt == 0 {
            doc! { "$in": [0_i64, null] }
        } else {
            doc! { "$eq": i64::from(ctx.attempt) }
        },
    };
    let mut scalar_guards = vec![
        doc! { "$eq": [{ "$type": "$status" }, "string"] },
        doc! { "$in": [{ "$type": "$shard_id" }, ["int", "long"]] },
        doc! { "$in": [{ "$type": "$op_lease.lease_until_ms" }, ["int", "long"]] },
    ];
    if require_lease {
        scalar_guards.push(doc! {
            "$gt": ["$op_lease.lease_until_ms", { "$toLong": "$$NOW" }]
        });
    }
    filter.insert("$expr", doc! { "$and": scalar_guards });
    Ok(filter)
}

pub(super) mod admitted {
    use super::*;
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
                let invalid =
                    |_| SandboxStoreError::Corrupt("invalid Sandbox work candidate".into());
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
    }
}

pub(crate) mod credential_maintenance {
    use super::*;
    use crate::sandbox::worker::credential_rotation::{
        CredentialMaintenanceGrant, HISTORICAL_CREDENTIAL_WIRE_FENCE,
    };
    use crate::sandbox::worker::{CREDENTIAL_EXPIRY_MARGIN, CREDENTIAL_ROTATION_AGE};
    use crate::store::sandbox_transactions::ApplyError;
    use crate::store::transaction_terminal::GuardedTerminal as _;
    use crate::store::{sandbox_mongo, MongoSandboxStore};
    use cma_am_mongo_primitives::guarded::{
        transition_with_fence_where, GuardedWriteError, TransitionOutcome,
    };
    use futures_util::TryStreamExt as _;
    use layer2_core::agent_ownership::WorkScope;
    use layer2_core::sandbox::{RuntimeBinding, SandboxCredentialAuthority, SandboxEventKind};
    use layer2_core::SandboxId;
    use mongodb::ClientSession;

    pub(in crate::store) fn active_grant_filter(
        sandbox: &Sandbox,
        grant: &CredentialMaintenanceGrant,
    ) -> Result<(Option<u64>, Document), SandboxStoreError> {
        let binding = sandbox
            .runtime
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        let fence = credential_fence(sandbox, binding, grant)?;
        let predicate = doc! { "$and": [
            credential_source(sandbox, binding, grant)?,
            doc! { "$expr": { "$and": [
                { "$eq": ["$credential_maintenance", { "$literal": encoded(grant)? }] },
                { "$gt": ["$credential_maintenance.lease_until_ms", { "$toLong": "$$NOW" }] },
            ] } },
        ] };
        Ok((fence, predicate))
    }

    pub(in crate::store) async fn write_active_credential(
        rows: &mongodb::Collection<Document>,
        session: &mut ClientSession,
        id: &str,
        fence: Option<u64>,
        predicate: Document,
        mutation: Document,
    ) -> Result<TransitionOutcome, GuardedWriteError> {
        if let Some(fence) = fence {
            return transition_with_fence_where(
                rows, session, id, fence, "active", predicate, mutation,
            )
            .await;
        }
        // A new major admission must invalidate the historical grant, even if
        // the status has already returned to Active at the first major fence.
        let outcome = rows
            .update_one(
                doc! {
                    "_id": id,
                    "status": "active",
                    "$and": [predicate, doc! { "$expr": {
                        "$in": [{ "$type": "$op_lease" }, ["missing", "null"]],
                    }}],
                },
                mutation,
            )
            .session(session)
            .await?;
        Ok(if outcome.matched_count == 1 {
            TransitionOutcome::Applied
        } else {
            TransitionOutcome::Superseded
        })
    }

    impl MongoSandboxStore {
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
                i64::try_from(CREDENTIAL_ROTATION_AGE.as_millis()).map_err(unavailable)?;
            let expiry_margin =
                i64::try_from(CREDENTIAL_EXPIRY_MARGIN.as_millis()).map_err(unavailable)?;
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
                .map_err(unavailable)?
                .try_collect()
                .await
                .map_err(unavailable)?;
            rows.into_iter()
                .map(|row| {
                    let sandbox = super::super::sandboxes::read_sandbox(&row)?;
                    let epoch = match row.get("owner_epoch") {
                        Some(Bson::Int64(epoch)) => *epoch,
                        Some(Bson::Int32(epoch)) => i64::from(*epoch),
                        None | Some(Bson::Null) => 0,
                        _ => return Err(SandboxStoreError::Conflict),
                    };
                    Ok((sandbox, u64::try_from(epoch).map_err(unavailable)?))
                })
                .collect()
        }

        pub(crate) async fn claim_credential_maintenance(
            &self,
            sandbox: &Sandbox,
            grant: &CredentialMaintenanceGrant,
        ) -> Result<bool, SandboxStoreError> {
            let binding = sandbox
                .runtime
                .as_ref()
                .ok_or(SandboxStoreError::Conflict)?;
            let mut session = self.client.start_session().await.map_err(unavailable)?;
            sandbox_mongo::start_transaction(&mut session)
                .await
                .map_err(unavailable)?;
            let fence = credential_fence(sandbox, binding, grant)?;
            let outcome = write_active_credential(
                &self.sandboxes,
                &mut session,
                sandbox.id.as_str(),
                fence,
                doc! { "$and": [
                    credential_source(sandbox, binding, grant)?,
                    doc! { "$expr": { "$and": [
                        { "$gt": [grant.lease_until_ms, { "$toLong": "$$NOW" }] },
                        { "$lte": [grant.lease_until_ms, { "$add": [{ "$toLong": "$$NOW" }, 15_000_i64] }] },
                        { "$lte": [
                            { "$ifNull": ["$credential_maintenance.lease_until_ms", 0_i64] },
                            { "$toLong": "$$NOW" },
                        ] },
                    ]}},
                ]},
                doc! { "$set": {
                    "credential_maintenance": encoded(grant)?,
                    "runtime_generation": grant.generation,
                } },
            )
            .await;
            match outcome {
                Ok(TransitionOutcome::Applied) => commit(&mut session).await.map(|()| true),
                Ok(_) => {
                    session.abort_guarded().await.map_err(unavailable)?;
                    Ok(false)
                }
                Err(error) => {
                    let _ = session.abort_guarded().await;
                    Err(unavailable(error))
                }
            }
        }

        pub(crate) async fn commit_credential_maintenance(
            &self,
            before: &Sandbox,
            grant: &CredentialMaintenanceGrant,
            delivered: &SandboxCredentialAuthority,
            at: String,
        ) -> Result<bool, SandboxStoreError> {
            let mut session = self.client.start_session().await.map_err(unavailable)?;
            sandbox_mongo::start_transaction(&mut session)
                .await
                .map_err(unavailable)?;
            let result = self
                .publish_credential_maintenance(&mut session, before, grant, delivered, at)
                .await;
            match result {
                Ok(TransitionOutcome::Applied) => commit(&mut session).await.map(|()| true),
                result => {
                    session.abort_guarded().await.map_err(unavailable)?;
                    match result {
                        Ok(_) => Ok(false),
                        Err(ApplyError::Domain(error)) => Err(error),
                        Err(ApplyError::Driver(error)) => Err(unavailable(error)),
                    }
                }
            }
        }

        pub(crate) async fn stage_managed_credential(
            &self,
            before: &Sandbox,
            grant: &CredentialMaintenanceGrant,
            authority: SandboxCredentialAuthority,
            at: String,
        ) -> Result<bool, SandboxStoreError> {
            if !before.credential.source.is_managed()
                || before.credential.pending.is_some()
                || before.credential.next_generation() != Some(authority.generation)
            {
                return Err(SandboxStoreError::Conflict);
            }
            let mut next = before.clone();
            next.credential.key_generation = authority.generation;
            next.credential.pending = Some(authority);
            advance_revision(&mut next, at)?;
            self.commit_credential_state(before, &next, grant, None)
                .await
        }

        pub(crate) async fn complete_managed_credential_cleanup(
            &self,
            before: &Sandbox,
            grant: &CredentialMaintenanceGrant,
            provider_key_id: &str,
            at: String,
        ) -> Result<bool, SandboxStoreError> {
            let mut next = before.clone();
            next.credential
                .revoke_debt
                .retain(|debt| debt.provider_key_id != provider_key_id);
            if !before.credential.source.is_managed()
                || before.credential.revoke_debt.len() == next.credential.revoke_debt.len()
            {
                return Err(SandboxStoreError::Conflict);
            }
            advance_revision(&mut next, at)?;
            self.commit_credential_state(before, &next, grant, Some(provider_key_id))
                .await
        }

        async fn commit_credential_state(
            &self,
            before: &Sandbox,
            next: &Sandbox,
            grant: &CredentialMaintenanceGrant,
            revoke_key: Option<&str>,
        ) -> Result<bool, SandboxStoreError> {
            let mut session = self.client.start_session().await.map_err(unavailable)?;
            sandbox_mongo::start_transaction(&mut session)
                .await
                .map_err(unavailable)?;
            let result = async {
                let updated = self
                    .update_credential_state(&mut session, before, next, grant)
                    .await?;
                if updated != TransitionOutcome::Applied {
                    return Ok(false);
                }
                if let Some(key) = revoke_key {
                    self.delete_credential_material(&mut session, before, key)
                        .await?;
                    if next.credential.revoke_debt.is_empty() {
                        self.append_credential_event(&mut session, next).await?;
                    }
                }
                Ok(true)
            }
            .await;
            match result {
                Ok(true) => commit(&mut session).await.map(|()| true),
                result => {
                    session.abort_guarded().await.map_err(unavailable)?;
                    result.map_err(store_error)
                }
            }
        }

        async fn publish_credential_maintenance(
            &self,
            session: &mut ClientSession,
            before: &Sandbox,
            grant: &CredentialMaintenanceGrant,
            delivered: &SandboxCredentialAuthority,
            at: String,
        ) -> Result<TransitionOutcome, ApplyError> {
            let domain = ApplyError::Domain;
            let binding = before
                .runtime
                .as_ref()
                .ok_or(domain(SandboxStoreError::Conflict))?;
            let previous = before
                .credential
                .current
                .as_ref()
                .ok_or(domain(SandboxStoreError::Conflict))?;
            let mut next = before.clone();
            let supplied = !before.credential.source.is_managed();
            if supplied {
                next.complete_live_credential_delivery(binding, delivered, at)
                    .map_err(|error| domain(SandboxStoreError::Corrupt(error.to_string())))?;
                if next.revision == before.revision {
                    return Ok(TransitionOutcome::Superseded);
                }
                next.credential
                    .revoke_debt
                    .retain(|debt| debt.provider_key_id != previous.provider_key_id);
            } else {
                // The managed digest binds the provider's returned grant. The
                // guarded source and pending authority bind the owner scope.
                if before.credential.pending.as_ref() != Some(delivered)
                    || before.credential.key_generation != delivered.generation
                    || previous.provider_key_id == delivered.provider_key_id
                {
                    return Ok(TransitionOutcome::Superseded);
                }
                next.credential
                    .queue_revoke(previous.provider_key_id.clone(), at.clone());
                next.credential.current = next.credential.pending.take();
                advance_revision(&mut next, at).map_err(domain)?;
            }
            let outcome = self
                .update_credential_state(session, before, &next, grant)
                .await?;
            if outcome == TransitionOutcome::Applied && supplied {
                // Only the local encrypted value belongs to CMA for supplied keys.
                self.delete_credential_material(session, before, &previous.provider_key_id)
                    .await?;
                self.append_credential_event(session, &next).await?;
            }
            Ok(outcome)
        }

        async fn update_credential_state(
            &self,
            session: &mut ClientSession,
            before: &Sandbox,
            next: &Sandbox,
            grant: &CredentialMaintenanceGrant,
        ) -> Result<TransitionOutcome, ApplyError> {
            let domain = ApplyError::Domain;
            let (fence, predicate) = active_grant_filter(before, grant).map_err(domain)?;
            let revision = signed(next.revision, "credential publication revision")
                .map_err(|error| domain(SandboxStoreError::Corrupt(error)))?;
            let outcome = write_active_credential(
                &self.sandboxes,
                session,
                before.id.as_str(),
                fence,
                predicate,
                doc! {
                    "$set": {
                        "revision": revision,
                        "updated_at": &next.updated_at,
                        "record.revision": revision,
                        "record.updated_at": &next.updated_at,
                        "record.credential": encoded(&next.credential).map_err(domain)?,
                    },
                    "$unset": { "credential_maintenance": "" },
                },
            )
            .await
            .map_err(|error| match error {
                cma_am_mongo_primitives::guarded::GuardedWriteError::Mongo(error) => {
                    ApplyError::Driver(error)
                }
                cma_am_mongo_primitives::guarded::GuardedWriteError::Invalid(error) => {
                    ApplyError::Domain(SandboxStoreError::Corrupt(error))
                }
            })?;
            if outcome == TransitionOutcome::Applied {
                super::super::sandbox_usage::save::record_saved(
                    self,
                    session,
                    next,
                    before.revision,
                )
                .await?;
            }
            Ok(outcome)
        }

        async fn delete_credential_material(
            &self,
            session: &mut ClientSession,
            sandbox: &Sandbox,
            provider_key_id: &str,
        ) -> Result<(), ApplyError> {
            let database = self.client.database(&self.sandboxes.namespace().db);
            database
                .collection::<Document>(super::super::sandbox_credentials::SANDBOX_CREDENTIALS)
                .delete_one(doc! {
                    "sandbox_id": sandbox.id.as_str(),
                    "owner": sandbox.owner.as_str(),
                    "provider_key_id": provider_key_id,
                })
                .session(session)
                .await
                .map_err(ApplyError::Driver)?;
            Ok(())
        }

        async fn append_credential_event(
            &self,
            session: &mut ClientSession,
            sandbox: &Sandbox,
        ) -> Result<(), ApplyError> {
            super::super::sandbox_events::append_in_transaction(
                self,
                session,
                &sandbox.id,
                sandbox.updated_at.clone(),
                SandboxEventKind::CredentialChanged {
                    key_generation: sandbox.credential.key_generation,
                },
            )
            .await?;
            Ok(())
        }
    }

    fn advance_revision(sandbox: &mut Sandbox, at: String) -> Result<(), SandboxStoreError> {
        if at < sandbox.updated_at {
            return Err(SandboxStoreError::Conflict);
        }
        sandbox.updated_at = at;
        sandbox.revision = sandbox
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        sandbox
            .validate()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
    }

    fn store_error(error: ApplyError) -> SandboxStoreError {
        match error {
            ApplyError::Domain(error) => error,
            ApplyError::Driver(error) => unavailable(error),
        }
    }

    fn credential_source(
        sandbox: &Sandbox,
        binding: &RuntimeBinding,
        grant: &CredentialMaintenanceGrant,
    ) -> Result<Document, SandboxStoreError> {
        Ok(doc! {
            "owner": sandbox.owner.as_str(),
            "revision": signed(sandbox.revision, "credential source revision")
                .map_err(SandboxStoreError::Corrupt)?,
            "shard_id": i32::from(layer2_core::sandbox_shard_id(sandbox.id.as_str())),
            "$expr": { "$and": [
                { "$eq": [{ "$ifNull": ["$runtime_generation", grant.generation] }, grant.generation] },
                { "$eq": ["$owner_epoch", grant.owner_epoch] },
                { "$eq": ["$record.runtime", { "$literal": encoded(binding)? }] },
                { "$eq": ["$record.credential", { "$literal": encoded(&sandbox.credential)? }] },
            ] },
        })
    }

    fn credential_fence(
        sandbox: &Sandbox,
        binding: &RuntimeBinding,
        grant: &CredentialMaintenanceGrant,
    ) -> Result<Option<u64>, SandboxStoreError> {
        if sandbox.status != SandboxStatus::Active
            || grant.member.is_empty()
            || grant.owner_epoch <= 0
            || grant.generation <= 0
            || binding.provision_generation != u64::try_from(grant.generation).ok()
            || binding.boot_id.as_deref() != Some(grant.boot_id.as_str())
        {
            return Err(SandboxStoreError::Conflict);
        }
        let fence = sandbox.operation_lease().map(|lease| lease.op_fence);
        if u64::try_from(grant.write_fence).ok()
            != Some(fence.unwrap_or(HISTORICAL_CREDENTIAL_WIRE_FENCE))
        {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(fence)
    }

    fn encoded(value: &impl serde::Serialize) -> Result<Document, SandboxStoreError> {
        mongodb::bson::serialize_to_document(value)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
    }

    fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
        SandboxStoreError::Unavailable(error.to_string())
    }

    async fn commit(session: &mut ClientSession) -> Result<(), SandboxStoreError> {
        use sandbox_mongo::CommitOutcome;
        match sandbox_mongo::commit_transaction(session).await {
            CommitOutcome::Committed => Ok(()),
            CommitOutcome::Retry(error)
            | CommitOutcome::Failed(error)
            | CommitOutcome::Unknown(error) => Err(unavailable(error)),
        }
    }
}

pub(super) const RENEWED_VERSION: i64 = 3;
/// Version four is the first envelope that may contain the strict warm
/// installation proof. Older renewed readers must refuse it before decoding.
pub(super) const PREPARED_VERSION: i64 = 4;
/// Custom image and scoped migration authority require compatible readers.
pub(super) const RUNTIME_MIGRATION_VERSION: i64 = 5;
/// The Sandbox record contains authoritative image-selection provenance.
pub(super) const RUNTIME_IMAGE_ORIGIN_VERSION: i64 = 6;
/// An explicitly selected image can carry managed Machine release authority.
pub(super) const MANAGED_MACHINE_ORIGIN_VERSION: i64 = 7;

pub(super) fn version(protocol: Option<WorkAuthorityProtocol>, prepared_installation: bool) -> i64 {
    if prepared_installation {
        PREPARED_VERSION
    } else if protocol.is_some() {
        RENEWED_VERSION
    } else {
        1
    }
}

pub(super) fn sandbox_version(sandbox: &Sandbox) -> i64 {
    if sandbox.managed_runtime_lane() == Some(ReleasedLane::Machine) {
        MANAGED_MACHINE_ORIGIN_VERSION
    } else if sandbox.lifecycle.runtime_image_origin.is_some() {
        RUNTIME_IMAGE_ORIGIN_VERSION
    } else if sandbox.lifecycle.custom_runtime.is_some()
        || sandbox.lifecycle.runtime_migration_admission.is_some()
    {
        RUNTIME_MIGRATION_VERSION
    } else {
        version(
            sandbox.work.authority_protocol,
            sandbox.work.prepared_installation_digest.is_some(),
        )
    }
}

pub(super) const SANDBOX_VERSIONS: [i64; 6] = [
    1,
    RENEWED_VERSION,
    PREPARED_VERSION,
    RUNTIME_MIGRATION_VERSION,
    RUNTIME_IMAGE_ORIGIN_VERSION,
    MANAGED_MACHINE_ORIGIN_VERSION,
];

pub(super) fn versions() -> Document {
    doc! {"$in": SANDBOX_VERSIONS.to_vec()}
}

pub(super) fn require(document: &Document) -> Result<(), String> {
    let version = match document.get("document_schema_version") {
        Some(Bson::Int64(version)) => Some(*version),
        Some(Bson::Int32(version)) => Some(i64::from(*version)),
        _ => None,
    };
    if version.is_some_and(|version| SANDBOX_VERSIONS.contains(&version)) {
        Ok(())
    } else {
        Err("unsupported ordinary-work envelope".into())
    }
}

pub(super) fn read<T: DeserializeOwned>(document: &Document) -> Result<T, String> {
    require(document)?;
    let record = document
        .get_document("record")
        .map_err(|_| "missing work record")?;
    let protocol = record
        .get_document("work")
        .map_err(|_| "missing work state")?
        .get("authority_protocol");
    let version = document.get("document_schema_version");
    let renewed = matches!(
        protocol,
        Some(Bson::String(value)) if value == "renewed_v1"
    );
    let proof = record
        .get_document("work")
        .ok()
        .is_some_and(|work| work.contains_key("prepared_installation_digest"));
    let migration = record
        .get_document("lifecycle")
        .ok()
        .is_some_and(|lifecycle| {
            lifecycle.contains_key("custom_runtime")
                || lifecycle.contains_key("runtime_migration_admission")
        });
    let origin = record
        .get_document("lifecycle")
        .ok()
        .and_then(|lifecycle| lifecycle.get("runtime_image_origin"));
    let valid_origin = match version {
        Some(Bson::Int64(RUNTIME_IMAGE_ORIGIN_VERSION) | Bson::Int32(6)) => {
            matches!(origin, Some(Bson::String(value)) if matches!(value.as_str(), "managed_desktop" | "user_selected"))
        }
        Some(Bson::Int64(MANAGED_MACHINE_ORIGIN_VERSION) | Bson::Int32(7)) => {
            matches!(origin, Some(Bson::String(value)) if value == "managed_machine") && !migration
        }
        _ => origin.is_none(),
    };
    if !valid_origin {
        return Err("runtime image origin disagrees with ordinary-work envelope".into());
    }
    let valid_version = match version {
        Some(Bson::Int64(1) | Bson::Int32(1)) => !renewed && !proof && !migration,
        Some(Bson::Int64(RENEWED_VERSION) | Bson::Int32(3)) => renewed && !proof && !migration,
        Some(Bson::Int64(PREPARED_VERSION) | Bson::Int32(4)) => proof && !migration,
        Some(Bson::Int64(RUNTIME_MIGRATION_VERSION) | Bson::Int32(5)) => migration,
        Some(
            Bson::Int64(RUNTIME_IMAGE_ORIGIN_VERSION | MANAGED_MACHINE_ORIGIN_VERSION)
            | Bson::Int32(6 | 7),
        ) => true,
        _ => false,
    };
    if !valid_version || (protocol.is_some() && !renewed) {
        return Err("ordinary-work writer floor disagrees with envelope".into());
    }
    mongodb::bson::deserialize_from_document(record.clone()).map_err(|error| error.to_string())
}

/// Only Sandbox/Workspace queries call this helper. Other aggregate schemas,
/// especially Agent's independently versioned envelope, keep their own contract.
/// Preserve unknown versions in a predicate so unsupported inputs still refuse.
pub(super) fn query(mut filter: Document) -> Document {
    if matches!(
        filter.get("document_schema_version"),
        Some(Bson::Int64(1) | Bson::Int32(1))
    ) {
        filter.insert("document_schema_version", versions());
    }
    for key in ["$and", "$or", "$nor"] {
        if let Some(Bson::Array(children)) = filter.get_mut(key) {
            for child in children {
                if let Bson::Document(document) = child {
                    *document = query(std::mem::take(document));
                }
            }
        }
    }
    filter
}

impl super::sandbox_mongo::MongoSandboxStore {
    pub(crate) fn with_renewable_work(mut self, enabled: bool) -> Self {
        self.renewable_work = enabled;
        self
    }

    pub(crate) fn with_workspace_authority_retry(mut self, enabled: bool) -> Self {
        self.workspace_authority_retry = enabled;
        self
    }
}

/// Generic lineage helpers can share a collection parameter without widening
/// the schema accepted for Agents, worktrees, or other persisted records.
pub(super) fn for_collection(rows: &mongodb::Collection<Document>, filter: Document) -> Document {
    if matches!(rows.name(), "sandboxes" | "workspaces") {
        query(filter)
    } else {
        filter
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(version: i64, protocol: Option<&str>, proof: bool) -> Document {
        let mut work = doc! {};
        if let Some(protocol) = protocol {
            work.insert("authority_protocol", protocol);
        }
        if proof {
            work.insert("prepared_installation_digest", "a".repeat(64));
        }
        doc! {"document_schema_version": version, "record": {"work": work}}
    }

    #[test]
    fn proof_schema_roundtrips_with_authority_off_or_on() {
        for (version, protocol, proof) in [
            (1, None, false),
            (RENEWED_VERSION, Some("renewed_v1"), false),
            (PREPARED_VERSION, None, true),
            (PREPARED_VERSION, Some("renewed_v1"), true),
        ] {
            assert!(read::<Document>(&record(version, protocol, proof)).is_ok());
        }
    }

    #[test]
    fn image_origin_requires_its_envelope_and_a_known_marker() {
        let mut document = record(RUNTIME_IMAGE_ORIGIN_VERSION, Some("renewed_v1"), false);
        assert!(read::<Document>(&document).is_err());
        let retained = document.get_document_mut("record").unwrap();
        retained.insert(
            "lifecycle",
            doc! {"runtime_image_origin": "managed_desktop"},
        );
        assert!(read::<Document>(&document).is_ok());
        document.insert("document_schema_version", RENEWED_VERSION);
        assert!(read::<Document>(&document).is_err());
        document.insert("document_schema_version", RUNTIME_IMAGE_ORIGIN_VERSION);
        document
            .get_document_mut("record")
            .unwrap()
            .insert("lifecycle", doc! {"runtime_image_origin": Bson::Null});
        assert!(read::<Document>(&document).is_err());
    }

    #[test]
    fn machine_origin_has_its_own_rollback_envelope() {
        let mut document = record(MANAGED_MACHINE_ORIGIN_VERSION, Some("renewed_v1"), false);
        let retained = document.get_document_mut("record").unwrap();
        retained.insert(
            "lifecycle",
            doc! {"runtime_image_origin": "managed_machine"},
        );
        assert!(read::<Document>(&document).is_ok());
        document.insert("document_schema_version", RUNTIME_IMAGE_ORIGIN_VERSION);
        assert!(read::<Document>(&document).is_err());
        document.insert("document_schema_version", MANAGED_MACHINE_ORIGIN_VERSION);
        document.get_document_mut("record").unwrap().insert(
            "lifecycle",
            doc! {"runtime_image_origin": "managed_machine", "custom_runtime": {}},
        );
        assert!(read::<Document>(&document).is_err());
    }

    #[test]
    fn proof_schema_rejects_mismatched_or_unknown_envelopes() {
        for document in [
            record(RENEWED_VERSION, Some("renewed_v1"), true),
            record(PREPARED_VERSION, None, false),
            record(1, Some("renewed_v1"), false),
            record(PREPARED_VERSION, Some("other"), true),
        ] {
            assert!(read::<Document>(&document).is_err());
        }
    }
}
