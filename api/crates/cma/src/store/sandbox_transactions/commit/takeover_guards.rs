//! Takeover guard verification and candidate-owner termination lookup.

use super::*;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, RollbackCause};
use crate::sandbox::{IssuanceIdentity, IssuanceState};
use crate::store::outbox_debts::{DebtResource, GuardRef, Origin, PreparedMintIdentity};
use crate::store::sandbox_transactions::MongoSandboxPhases;
use cma_core_store::guarded::{check_fence, FenceCheck};
use cma_core_store::sandbox_transactions::{
    operation_claims::LostIssuance,
    operation_phase::{RollbackMarker, SandboxPhases},
    phase_write::unavailable,
};
use futures_util::TryStreamExt as _;
use layer2_core::agent_ownership::WorkScope;
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::CompensationDebtKind;
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::options::{ReadConcern, ReadPreference};

use super::super::atomic_retire::guard_error;

impl MongoSandboxPhases<'_> {
    /// Query the exact foreign owners of active candidate operations in `scope`
    /// and return those durably marked terminated in `cma_agent_manager_members`.
    pub(in crate::store) async fn terminated_candidate_owners(
        store: &MongoSandboxStore,
        scope: &WorkScope<'_>,
        now_ms: i64,
    ) -> Result<Vec<String>, SandboxStoreError> {
        if scope.buckets.is_empty() {
            return Ok(Vec::new());
        }
        let buckets: Vec<i32> = scope.buckets.iter().copied().map(i32::from).collect();
        let owners = store
            .sandboxes
            .distinct(
                "op_lease.owner_member",
                doc! {
                    "shard_id": { "$in": buckets },
                    "status": { "$in": ["provisioning", "pausing", "reviving", "rotating"] },
                    "op_lease.phase": { "$in": ["executing", "fencing_rollback"] },
                    "op_lease.owner_member": { "$ne": scope.member_instance_id },
                    "op_lease.lease_until_ms": { "$gt": now_ms },
                },
            )
            .await
            .map_err(unavailable)?;
        let foreign: Vec<String> = owners
            .into_iter()
            .filter_map(|value| match value {
                Bson::String(member) if !member.is_empty() => Some(member),
                _ => None,
            })
            .collect();
        if foreign.is_empty() {
            return Ok(Vec::new());
        }
        let members = store
            .client
            .database(&store.sandboxes.namespace().db)
            .collection::<Document>(crate::store::agent_ownership::MEMBERS);
        let rows: Vec<Document> = members
            .find(doc! {
                "_id": { "$in": foreign },
                "terminated_by_incarnation": { "$type": "string", "$ne": "" },
                "$expr": { "$lte": ["$expires_at", "$$NOW"] },
            })
            .projection(doc! { "_id": 1 })
            .selection_criteria(ReadPreference::Primary.into())
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)?
            .try_collect()
            .await
            .map_err(unavailable)?;
        Ok(rows
            .into_iter()
            .filter_map(|row| row.get_str("_id").ok().map(str::to_owned))
            .collect())
    }
}

pub(in crate::store::sandbox_transactions) async fn apply_lost_create_issuance_rollback(
    phases: &SandboxPhases<'_, MongoSandboxStore>,
    ctx: &OperationContext,
    session: &mut mongodb::ClientSession,
    lost: LostIssuance,
) -> Result<Confirmed<RollbackMarker>, ApplyError> {
    match check_fence(
        &phases.store.sandboxes,
        session,
        ctx.resource_id(),
        ctx.lease.op_fence,
    )
    .await
    .map_err(guard_error)?
    {
        FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
        FenceCheck::Superseded => return Ok(Confirmed::Superseded),
        FenceCheck::Current => {}
    }
    let ready = phases
        .filters(ctx, OpExecPhase::Executing, true)
        .map_err(ApplyError::Domain)?;
    let Some(sandbox_row) = phases
        .store
        .sandboxes
        .find_one(ready.clone())
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
    else {
        return Ok(Confirmed::Superseded);
    };
    let Ok(sandbox) = crate::store::sandboxes::read_sandbox(&sandbox_row) else {
        return Ok(Confirmed::Superseded);
    };
    if sandbox.id != ctx.sandbox_id
        || !sandbox.credential.source.is_managed()
        || sandbox.credential.next_generation() != Some(1)
        || sandbox.credential.current.is_some()
        || sandbox.credential.pending.is_some()
    {
        return Ok(Confirmed::Superseded);
    }
    let db = phases
        .store
        .client
        .database(&phases.store.sandboxes.namespace().db);
    let intents =
        db.collection::<Document>(crate::store::sandbox_credentials::issuance::COLLECTION);
    let Some(intent_row) = intents
        .find_one(doc! { "_id": ctx.sandbox_id.as_str() })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
    else {
        return Ok(Confirmed::Superseded);
    };
    let Ok(intent) = crate::store::sandbox_credentials::issuance_record::decode(intent_row) else {
        return Ok(Confirmed::Superseded);
    };
    let expected_op_id = ctx.keys().credential_issuance_key();
    if intent.sandbox_id != ctx.sandbox_id
        || intent.owner != sandbox.owner
        || intent.operation_id != expected_op_id.as_str()
        || intent.generation != 1
        || intent.original_fence != ctx.lease.originating_fence()
        || intent.original_holder.is_empty()
        || intent.state != IssuanceState::Unknown
        || (lost == LostIssuance::Predecessor
            && (ctx.lease.op_fence <= intent.original_fence
                || intent.original_holder == ctx.lease.owner_member))
    {
        return Ok(Confirmed::Superseded);
    }
    let IssuanceIdentity::Prepared {
        provider_identity,
        request_digest,
    } = &intent.identity
    else {
        return Ok(Confirmed::Superseded);
    };
    // Match the exact Create mint guard recorded on the parent and outbox.
    let origin = Origin {
        resource: DebtResource::Sandbox(ctx.sandbox_id.clone()),
        sandbox_id: ctx.sandbox_id.clone(),
        owner_id: sandbox.owner.clone(),
        op_id: ctx.lease.op_id.clone(),
        op_fence: ctx.lease.originating_fence(),
        write_fence: ctx.lease.op_fence,
    };
    let guard = GuardRef {
        debt_key: origin.debt_key(CompensationDebtKind::CredentialRevoke),
        mint_key: expected_op_id,
        origin,
    };
    if sandbox_row.get_str("mint_dispatch_guard_key").ok() != Some(guard.debt_key.as_str()) {
        return Ok(Confirmed::Superseded);
    }
    let guard_row = match phases
        .store
        .outbox_debts()
        .read_guard(session, &guard)
        .await
    {
        Ok(row) => row,
        Err(crate::store::outbox_debts::WriterError::Mongo(error)) => {
            return Err(ApplyError::Driver(error));
        }
        Err(_) => return Ok(Confirmed::Superseded),
    };
    if guard_row.get_str("status").ok() != Some("guard_pending")
        || guard_row.contains_key("guard_resolution")
    {
        return Ok(Confirmed::Superseded);
    }
    let Ok(prepared_doc) = guard_row.get_document("prepared") else {
        return Ok(Confirmed::Superseded);
    };
    let Ok(prepared): Result<PreparedMintIdentity, _> =
        bson::deserialize_from_document(prepared_doc.clone())
    else {
        return Ok(Confirmed::Superseded);
    };
    if prepared.provider_identity != *provider_identity
        || prepared.request_digest != *request_digest
    {
        return Ok(Confirmed::Superseded);
    }
    // Prove the credential issuer held the write fence within this
    // operation's fenced ownership lineage when reserving the mint guard.
    let Ok(issuing_member) = guard_row.get_str("mint_issuing_member") else {
        return Ok(Confirmed::Superseded);
    };
    let Some(issuing_fence) = guard_row
        .get_i64("mint_issuing_fence")
        .ok()
        .and_then(|value| u64::try_from(value).ok())
    else {
        return Ok(Confirmed::Superseded);
    };
    if issuing_member.is_empty()
        || issuing_member != intent.original_holder
        || issuing_fence < ctx.lease.originating_fence()
        || issuing_fence > ctx.lease.op_fence
        || (lost == LostIssuance::Predecessor
            && (issuing_member == ctx.lease.owner_member || issuing_fence == ctx.lease.op_fence))
    {
        return Ok(Confirmed::Superseded);
    }
    let creds = db.collection::<Document>(crate::store::sandbox_credentials::SANDBOX_CREDENTIALS);
    let cred_id = crate::store::sandbox_credentials::credential_id(&ctx.sandbox_id, 1);
    if creds
        .find_one(doc! { "_id": cred_id })
        .projection(doc! { "_id": 1 })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .is_some()
    {
        return Ok(Confirmed::Superseded);
    }
    phases
        .write_rollback_marker(ctx, session, ready, RollbackCause::EffectRefused, None)
        .await
}

/// Confirm the singleton D1 compensation row for an unpublished Revive mint.
/// The caller retains the successor Sandbox write in this same session.
pub(in crate::store) async fn settled_revive_mint(
    database: &mongodb::Database,
    session: &mut mongodb::ClientSession,
    intent: &crate::sandbox::CredentialIssuance,
) -> Result<bool, ApplyError> {
    use crate::sandbox::IssuanceIdentity;
    use crate::store::outbox_debts::CredentialTarget;
    use layer2_core::{CompensationDebtKind, DeterministicKeyTree, OutboxStatus};

    let IssuanceIdentity::Prepared {
        provider_identity,
        request_digest,
    } = &intent.identity
    else {
        return Ok(false);
    };
    let invalid = |error: &dyn std::fmt::Display| {
        ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
    };
    let sandbox = intent.sandbox_id.as_str();
    let fence = i64::try_from(intent.original_fence).map_err(|error| invalid(&error))?;
    let kind = CompensationDebtKind::CredentialRevoke;
    let key = cma_service_migrations::atomic_lifecycle::debt_key(
        sandbox,
        kind.as_str(),
        intent.original_fence,
    );
    let target = bson::serialize_to_document(&CredentialTarget::Mint {
        mint_op_id: intent.operation_id.clone(),
        provider_identity: provider_identity.clone(),
        request_digest: request_digest.clone(),
    })
    .map_err(|error| invalid(&error))?;
    let Some(row) = database
        .collection::<Document>(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS)
        .find_one(doc! { "_id": &key })
        .session(session)
        .await
        .map_err(ApplyError::Driver)?
    else {
        return Ok(false);
    };
    let identity = [
        ("_id", key.as_str()),
        ("debt_key", key.as_str()),
        ("kind", kind.as_str()),
        ("sandbox_id", sandbox),
        ("resource_kind", "sandbox"),
        ("resource_id", sandbox),
        ("owner_id", intent.owner.as_str()),
        ("status", OutboxStatus::Settled.as_str()),
    ];
    let integer = |name| match row.get(name) {
        Some(bson::Bson::Int32(value)) => Some(i64::from(*value)),
        Some(bson::Bson::Int64(value)) => Some(*value),
        _ => None,
    };
    let payload = doc! { "targets": [target] };
    let required_absent = [
        "guard_resolution",
        "prepared",
        "retirement_successor",
        "claim",
    ];
    if identity
        .iter()
        .any(|(field, expected)| row.get_str(field).ok() != Some(*expected))
        || integer("op_fence") != Some(fence)
        || integer("shard_id") != Some(i64::from(layer2_core::sandbox_shard_id(sandbox)))
        || row.get_document("payload").ok() != Some(&payload)
        || row.get("source_guard") != Some(&bson::Bson::Null)
        || required_absent.iter().any(|field| row.contains_key(field))
    {
        return Ok(false);
    }
    let Some(op_id) = row.get_str("op_id").ok().filter(|id| !id.is_empty()) else {
        return Ok(false);
    };
    let derived =
        DeterministicKeyTree::new(sandbox, op_id, intent.original_fence).credential_issuance_key();
    let valid_settlement = row.get_document("settlement").is_ok_and(|settlement| {
        settlement.len() == 2
            && settlement.get_i64("at_ms").is_ok_and(|at| at > 0)
            && settlement
                .get_str("evidence_id")
                .is_ok_and(|id| !id.trim().is_empty() && id.len() <= 256)
    });
    Ok(derived.as_str() == intent.operation_id
        && integer("attempts").is_some_and(|attempts| attempts > 0)
        && integer("created_at_ms").is_some_and(|at| at > 0)
        && integer("next_attempt_at_ms").is_some_and(|at| at > 0)
        && valid_settlement)
}
