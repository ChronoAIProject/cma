//! The parent write and debt records share the caller's MongoDB transaction.

use std::time::Duration;

use cma_am_mongo_primitives::guarded::{
    check_fence, preempt_with_fence, FenceCheck, GuardedWriteError, PreemptionOutcome,
    TransitionOutcome,
};
use cma_am_mongo_primitives::guarded_update;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::SandboxEventKind;
use layer2_core::{sandbox_shard_id, SandboxId, SubjectId};
use mongodb::bson::{doc, Bson, DateTime, Document};
use mongodb::ClientSession;
use serde::Serialize;

use super::{append_in_transaction, ApplyError, MongoSandboxStore};
use crate::sandbox::native_retire::{
    retirement_time, RetireAdmission, RetireRequest, RetireTarget, RetirementOutcome,
    RetirementPublication, RetirementReceipt,
};

use crate::store::native_retirement_action::{
    advance_past_migrated_debt, debt_writer_error, retirement_origin_fence, settled_home_fields,
    slot_release_origin, validate_expected_debts,
};
use crate::store::outbox_debts::{DebtResource, DebtWriter, ExpectedDebtGroups, Origin};
const SEAL: &str = "retirement_seal";
const EXPECTED_DEBTS: &str = "retirement_expected_debt_groups";
const SLOT_RELEASE_ORIGIN: &str = "owner_slot_release_origin";

pub(in crate::store) struct Seal {
    pub receipt: RetirementReceipt,
    debts: ExpectedDebtGroups,
}

struct Parent {
    status: SandboxStatus,
    revision: i64,
    lease: Option<ActiveOpLease>,
    row: Document,
}

impl Parent {
    async fn load(
        store: &MongoSandboxStore,
        tx: &mut ClientSession,
        sandbox_id: &SandboxId,
        owner: &SubjectId,
    ) -> Result<Option<Self>, ApplyError> {
        let Some(row) = store
            .sandboxes
            .find_one(doc! { "_id": sandbox_id.as_str(), "owner": owner.as_str() })
            .session(&mut *tx)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(None);
        };
        let record = row.get_document("record").map_err(corrupt)?;
        let status = row.get("status").ok_or_else(|| corrupt("missing status"))?;
        if record.get_str("id").ok() != Some(sandbox_id.as_str())
            || record.get_str("owner").ok() != Some(owner.as_str())
            || record.get("status") != Some(status)
            || row.get("revision") != record.get("revision")
        {
            return Err(corrupt("retirement parent projections disagree"));
        }
        Ok(Some(Self {
            status: mongodb::bson::deserialize_from_bson(status.clone()).map_err(corrupt)?,
            revision: row.get_i64("revision").map_err(corrupt)?,
            lease: row
                .get("op_lease")
                .filter(|value| **value != Bson::Null)
                .map(|value| mongodb::bson::deserialize_from_bson(value.clone()))
                .transpose()
                .map_err(corrupt)?,
            row,
        }))
    }

    fn archive_pending(&self) -> Result<bool, ApplyError> {
        crate::store::retirement_archive::archive_pending(&self.row).map_err(corrupt)
    }
}

impl Seal {
    pub(in crate::store) fn read_snapshot(
        row: &Document,
    ) -> Result<(layer2_core::sandbox::Sandbox, ActiveOpLease, Self), SandboxStoreError> {
        let invalid = || SandboxStoreError::Corrupt("invalid retirement lease".into());
        let sandbox = crate::store::sandboxes::read_sandbox(row)?;
        let lease = mongodb::bson::deserialize_from_document(
            row.get_document("op_lease").map_err(|_| invalid())?.clone(),
        )
        .map_err(|_| invalid())?;
        let seal =
            Self::read(row, &sandbox.id, &sandbox.owner, &lease).map_err(|error| match error {
                ApplyError::Domain(error) => error,
                ApplyError::Driver(error) => SandboxStoreError::Unavailable(error.to_string()),
            })?;
        Ok((sandbox, lease, seal))
    }

    pub(in crate::store) fn read(
        row: &Document,
        sandbox_id: &SandboxId,
        owner: &SubjectId,
        lease: &ActiveOpLease,
    ) -> Result<Seal, ApplyError> {
        let receipt = row
            .get_document(SEAL)
            .and_then(|seal| seal.get_document("receipt"))
            .map_err(corrupt)?;
        let debts = row.get_document(EXPECTED_DEBTS).map_err(corrupt)?;
        let seal = Seal {
            receipt: mongodb::bson::deserialize_from_document(receipt.clone()).map_err(corrupt)?,
            debts: mongodb::bson::deserialize_from_document(debts.clone()).map_err(corrupt)?,
        };
        if seal.receipt.sandbox_id != *sandbox_id
            || seal.receipt.owner != *owner
            || lease.op_kind != MajorOpKind::RetireSandbox
            || seal.receipt.op_id != lease.op_id
            || !(1..=lease.op_fence).contains(&seal.receipt.op_fence)
            || seal.receipt.op_fence != retirement_origin_fence(row, lease)?
            || row.get_bool("owner_slot_released").ok() != Some(true)
        {
            return Err(corrupt("retirement seal lineage disagrees"));
        }
        validate_expected_debts(&origin(&seal.receipt, lease.op_fence), &seal.debts)?;
        Ok(seal)
    }
}

/// W44/W45. The failed-create and reviewed routes can join their already-open
/// session so authorization evidence and child closure cannot commit separately.
pub(in crate::store) async fn seal_in_transaction(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    request: &RetireRequest<'_>,
) -> Result<RetirementOutcome, ApplyError> {
    let parent = Parent::load(store, tx, request.sandbox_id, request.owner)
        .await?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    let lease = match request
        .admit(parent.status, parent.lease.as_ref())
        .map_err(ApplyError::Domain)?
    {
        RetireAdmission::Seal(lease) => lease,
        RetireAdmission::Replay => {
            let lease = parent
                .lease
                .as_ref()
                .ok_or_else(|| corrupt("retirement lease is missing"))?;
            if lease.op_kind != MajorOpKind::RetireSandbox
                || check_fence(
                    &store.sandboxes,
                    tx,
                    request.sandbox_id.as_str(),
                    lease.op_fence,
                )
                .await
                .map_err(guard_error)?
                    != FenceCheck::Current
            {
                return Err(ApplyError::Domain(SandboxStoreError::Conflict));
            }
            let sandbox =
                crate::store::sandboxes::read_sandbox(&parent.row).map_err(ApplyError::Domain)?;
            let receipt =
                Seal::read(&parent.row, request.sandbox_id, request.owner, lease)?.receipt;
            if parent.status == SandboxStatus::Retired {
                return Ok(RetirementOutcome::Retired {
                    receipt,
                    purge_after: sandbox
                        .purge_after
                        .ok_or_else(|| corrupt("retirement deadline is missing"))?,
                });
            }
            return Ok(RetirementOutcome::Replayed(receipt));
        }
    };

    let first_fence = lease.op_fence;
    let lease =
        advance_past_migrated_debt(store, tx, request, lease, parent.lease.is_some()).await?;
    let now = retirement_time(request.now_ms, Duration::ZERO).map_err(ApplyError::Domain)?;
    let receipt = RetirementReceipt {
        sandbox_id: request.sandbox_id.clone(),
        owner: request.owner.clone(),
        op_id: lease.op_id.clone(),
        op_fence: lease.op_fence,
        accepted_at_ms: request.now_ms,
    };
    let origin = origin(&receipt, lease.op_fence);
    // Create and retirement serialize on this owner record. Retire releases
    // the slot here without charging or waiting on physical-home cleanup.
    store
        .sandbox_admissions
        .update_one(
            doc! { "_id": request.owner.as_str() },
            doc! {
                "$inc": { "fence": 1_i64 },
                "$setOnInsert": { "document_schema_version": super::DOCUMENT_SCHEMA_VERSION },
            },
        )
        .upsert(true)
        .session(&mut *tx)
        .await
        .map_err(ApplyError::Driver)?;

    let mut fields = status_fields(&parent, SandboxStatus::Retiring, &now)?;
    fields.extend(doc! {
        "owner_slot_released": true,
        "shard_id": i32::from(sandbox_shard_id(request.sandbox_id.as_str())),
        "work_pending": false,
        "work_ready_at": &now,
        "work_lease_expires_at": Bson::Null,
        "record.work.step": { "kind": "none" },
        "record.work.ready_at": &now,
        "record.work.attempts": 0,
    });
    fields.insert(
        SLOT_RELEASE_ORIGIN,
        slot_release_origin(&parent.row, &receipt)?,
    );
    if let Some(predecessor) = parent
        .lease
        .as_ref()
        .filter(|_| lease.op_fence != first_fence)
    {
        fields.extend(doc! {
            "retirement_preemption.predecessor_op_id": &predecessor.op_id,
            "retirement_preemption.predecessor_write_fence": i64::try_from(predecessor.op_fence).map_err(corrupt)?,
            "retirement_preemption.retire_op_id": &receipt.op_id,
            "retirement_preemption.retire_fence": i64::try_from(receipt.op_fence).map_err(corrupt)?,
        });
    }
    let mutation = doc! {
        "$set": fields,
        "$unset": {
            "pending_followup_update": "",
            "rollback_image": "",
            "record.lifecycle.pending_followup_update": "",
            "record.lifecycle.rollback_image": "",
            "record.lifecycle.operation": "",
            "record.lifecycle.runtime_provision": "",
            "record.lifecycle.home_recovery": "",
            "record.lifecycle.paused_notice": "",
            "record.work.lease": "",
            "record.work.retirement_credential_recovery": "",
            "record.failure": "",
        },
    };
    match preempt_with_fence(
        &store.sandboxes,
        tx,
        request.sandbox_id.as_str(),
        encode(&lease)?,
        mutation,
    )
    .await
    .map_err(guard_error)?
    {
        PreemptionOutcome::Applied { fence } if fence == lease.op_fence => {}
        _ => return Err(ApplyError::Domain(SandboxStoreError::Conflict)),
    }

    let inventory = crate::store::native_retirement_action::seal_children_and_inventory(
        store,
        tx,
        &parent.row,
        &origin,
        &now,
        request.now_ms,
        request.member,
    )
    .await?;
    let (debts, no_effect) = inventory
        .write_debts(store, tx, &origin, request.now_ms)
        .await?;
    validate_expected_debts(&origin, &debts)?;
    let mutation = doc! { "$set": {
        SEAL: { "receipt": encode(&receipt)? },
        EXPECTED_DEBTS: encode(&debts)?,
        "retirement_no_effect_proofs": mongodb::bson::serialize_to_bson(&no_effect)
            .map_err(corrupt)?,
    }};
    if guarded_update!(
        &store.sandboxes,
        tx,
        request.sandbox_id.as_str(),
        lease.op_fence,
        SandboxStatus::Retiring.as_str(),
        mutation,
    )
    .await
    .map_err(guard_error)?
        != TransitionOutcome::Applied
    {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    append_in_transaction(
        store,
        tx,
        request.sandbox_id,
        now,
        SandboxEventKind::StatusChanged {
            from: mongodb::bson::deserialize_from_bson(Bson::String(parent.status.as_str().into()))
                .map_err(corrupt)?,
            to: layer2_core::sandbox::SandboxStatus::Retiring,
        },
    )
    .await?;
    Ok(RetirementOutcome::Sealed(receipt))
}

/// W46. An outbox wake is a hint to recheck MongoDB. Only the worker's durable
/// exact home release settlement qualifies as physical finality.
pub(in crate::store) async fn publish_in_transaction(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    target: &RetireTarget<'_>,
    now_ms: i64,
    retention: Duration,
) -> Result<RetirementPublication, ApplyError> {
    use RetirementPublication::{Pending, Retired, StaleFence, Superseded};
    let Some(parent) = Parent::load(store, tx, target.sandbox_id, target.owner).await? else {
        return Ok(Superseded);
    };
    match check_fence(
        &store.sandboxes,
        tx,
        target.sandbox_id.as_str(),
        target.write_fence,
    )
    .await
    .map_err(guard_error)?
    {
        FenceCheck::Current => {}
        FenceCheck::StaleFence => return Ok(StaleFence),
        FenceCheck::Superseded => return Ok(Superseded),
    }
    let Some(lease) = parent
        .lease
        .as_ref()
        .filter(|lease| lease.op_kind == MajorOpKind::RetireSandbox && lease.op_id == target.op_id)
    else {
        return Ok(Superseded);
    };
    if !matches!(
        parent.status,
        SandboxStatus::Retiring | SandboxStatus::Retired
    ) {
        return Ok(Superseded);
    }
    let seal = Seal::read(&parent.row, target.sandbox_id, target.owner, lease)?;
    if parent.status == SandboxStatus::Retired {
        let sandbox =
            crate::store::sandboxes::read_sandbox(&parent.row).map_err(ApplyError::Domain)?;
        return Ok(Retired {
            purge_after: sandbox
                .purge_after
                .ok_or_else(|| corrupt("retirement deadline is missing"))?,
        });
    }
    if !store
        .outbox_debts()
        .settled_for_fence(tx, &origin(&seal.receipt, target.write_fence), &seal.debts)
        .await
        .map_err(debt_writer_error)?
        .is_closed()
    {
        return Ok(Pending);
    }
    if parent.archive_pending()? {
        return Ok(Pending);
    }

    let at = retirement_time(now_ms, Duration::ZERO).map_err(ApplyError::Domain)?;
    let purge_after = retirement_time(now_ms, retention).map_err(ApplyError::Domain)?;
    let mut fields = status_fields(&parent, SandboxStatus::Retired, &at)?;
    fields.extend(settled_home_fields(&parent.row, target.sandbox_id)?);
    fields.extend(doc! {
        "retired_at": &at,
        "record.retired_at": &at,
        "purge_after": &purge_after,
        "record.purge_after": &purge_after,
        "runtime_version": Bson::Null,
        "record.credential.delivered": false,
        "record.credential.revoke_debt": Bson::Array(Vec::new()),
    });
    let mutation = doc! {
        "$set": fields,
        "$unset": {
            "record.runtime": "",
            "record.lifecycle.runtime_provision": "",
            "record.lifecycle.suspended_runtime": "",
            "record.credential.current": "",
            "record.credential.pending": "",
        },
    };
    match guarded_update!(
        &store.sandboxes,
        tx,
        target.sandbox_id.as_str(),
        target.write_fence,
        SandboxStatus::Retiring.as_str(),
        mutation,
    )
    .await
    .map_err(guard_error)?
    {
        TransitionOutcome::Applied => {}
        TransitionOutcome::StaleFence => return Ok(StaleFence),
        TransitionOutcome::Superseded => return Ok(Superseded),
    }
    append_in_transaction(
        store,
        tx,
        target.sandbox_id,
        at,
        SandboxEventKind::StatusChanged {
            from: layer2_core::sandbox::SandboxStatus::Retiring,
            to: layer2_core::sandbox::SandboxStatus::Retired,
        },
    )
    .await?;
    Ok(Retired { purge_after })
}

/// Purge and verified account erasure call this inside their deletion session.
/// Only authorized account erasure omits the normal retention deadline.
pub(in crate::store) async fn retirement_allows_removal(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    target: &RetireTarget<'_>,
    retention_now: Option<&str>,
) -> Result<bool, ApplyError> {
    let current = check_fence(
        &store.sandboxes,
        tx,
        target.sandbox_id.as_str(),
        target.write_fence,
    )
    .await
    .map_err(guard_error)?;
    if current != FenceCheck::Current {
        return Ok(false);
    }
    let Some(parent) = Parent::load(store, tx, target.sandbox_id, target.owner).await? else {
        return Ok(false);
    };
    let Some(lease) = parent
        .lease
        .as_ref()
        .filter(|lease| lease.op_kind == MajorOpKind::RetireSandbox && lease.op_id == target.op_id)
    else {
        return Ok(false);
    };
    if parent.status != SandboxStatus::Retired || parent.archive_pending()? {
        return Ok(false);
    }
    let deadline = parent.row.get_str("purge_after").map_err(corrupt)?;
    let record = parent.row.get_document("record").map_err(corrupt)?;
    if record.get_str("purge_after").map_err(corrupt)? != deadline {
        return Err(corrupt("retirement deadline projections disagree"));
    }
    let deadline = DateTime::parse_rfc3339_str(deadline).map_err(corrupt)?;
    if let Some(now) = retention_now {
        let now = DateTime::parse_rfc3339_str(now).map_err(corrupt)?;
        if now < deadline {
            return Ok(false);
        }
    }
    let seal = Seal::read(&parent.row, target.sandbox_id, target.owner, lease)?;
    Ok(store
        .outbox_debts()
        .settled_for_fence(tx, &origin(&seal.receipt, target.write_fence), &seal.debts)
        .await
        .map_err(debt_writer_error)?
        .is_closed())
}

fn origin(receipt: &RetirementReceipt, write_fence: u64) -> Origin {
    Origin {
        resource: DebtResource::Sandbox(receipt.sandbox_id.clone()),
        sandbox_id: receipt.sandbox_id.clone(),
        owner_id: receipt.owner.clone(),
        op_id: receipt.op_id.clone(),
        op_fence: receipt.op_fence,
        write_fence,
    }
}

fn status_fields(parent: &Parent, status: SandboxStatus, at: &str) -> Result<Document, ApplyError> {
    let revision = parent
        .revision
        .checked_add(1)
        .ok_or_else(|| corrupt("retirement revision overflow"))?;
    Ok(doc! {
        "status": status.as_str(),
        "record.status": status.as_str(),
        "revision": revision,
        "record.revision": revision,
        "updated_at": at,
        "record.updated_at": at,
    })
}

pub(super) fn encode(value: &impl Serialize) -> Result<Document, ApplyError> {
    mongodb::bson::serialize_to_document(value).map_err(corrupt)
}

pub(super) fn corrupt(error: impl std::fmt::Display) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
}

pub(super) fn guard_error(error: GuardedWriteError) -> ApplyError {
    match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(error) => corrupt(error),
    }
}
