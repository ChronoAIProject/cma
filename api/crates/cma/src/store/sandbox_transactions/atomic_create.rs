//! Same-session persistence for the admitted Sandbox create operation.

use cma_am_mongo_primitives::guarded::{
    transition_with_fence_where, GuardedWriteError, TransitionOutcome,
};
use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxHome, SandboxStatus};
use layer2_core::{sandbox_shard_id, CompensationDebtKind};
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use mongodb::bson::{doc, serialize_to_document, DateTime, Document};
use mongodb::ClientSession;

use super::{signed, ApplyError};
use crate::sandbox::worker::fenced_timeout::{
    OperationContext, OperationResource, ProviderObjectVersion, QuiescenceTarget,
};
use crate::store::outbox_debts::{
    DebtResource, DebtWriter, GuardOutcome, GuardRef, HomeTarget, Op1RollbackAuthority,
    Op1SuccessAuthority, Origin, OwnerSlotReleaseOrigin, PendingIntent, PreparedMintIdentity,
    WriterError,
};
use crate::store::work_schema::sandbox_phase_filter;
use crate::store::MongoSandboxStore;

const ALLOCATION_DISPATCH: &str = "op_create_allocation_dispatch";

pub(in crate::store) fn create_admission_context(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    prepared: bool,
    admitted_at: DateTime,
) -> Result<OperationContext, SandboxStoreError> {
    let bucket = sandbox_shard_id(sandbox.id.as_str());
    let member = store
        .sandbox_admission_routing()
        .and_then(|routing| routing.snapshot(tokio::time::Instant::now()))
        .and_then(|view| {
            view.owner_of(bucket)
                .map(|member| member.instance_id.clone())
        })
        .ok_or_else(|| {
            SandboxStoreError::Unavailable("Sandbox create placement is unavailable".into())
        })?;
    let (kind, runtime_generation, claim) = if prepared {
        let runtime_generation = sandbox
            .runtime
            .as_ref()
            .and_then(|binding| binding.provision_generation)
            .filter(|generation| *generation > 0)
            .ok_or(SandboxStoreError::Conflict)?;
        let claim = sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.native_pool.as_ref())
            .and_then(|native| native.claim.as_ref())
            .filter(|claim| claim.request.runtime_generation == runtime_generation)
            .ok_or(SandboxStoreError::Conflict)?;
        (
            MajorOpKind::ClaimPreparedSandbox,
            runtime_generation,
            Some(ProviderObjectVersion {
                uid: claim.uid.clone(),
                resource_version: claim.resource_version.clone(),
            }),
        )
    } else {
        if sandbox.runtime.is_some() {
            return Err(SandboxStoreError::Conflict);
        }
        (MajorOpKind::ProvisionSandbox, 1, None)
    };
    let operation_id = format!("create:{}", sandbox.id);
    let lease = ActiveOpLease::successor(
        None,
        operation_id,
        kind,
        member,
        admitted_at.timestamp_millis(),
    )
    .ok_or(SandboxStoreError::Conflict)?;
    Ok(OperationContext {
        sandbox_id: sandbox.id.clone(),
        resource: OperationResource::Sandbox,
        lease,
        owner_epoch: 1,
        runtime_generation,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: DeterministicKeyTree::runtime_allocation_name(sandbox.id.as_str()),
            claim,
            controller: None,
        },
    })
}

/// Admits the parent and mint guard with the owner's existing admission
/// transaction. The caller holds the owner fence and owns the commit.
pub(in crate::store) async fn insert_create_with_guard(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    sandbox: &Sandbox,
    ctx: &OperationContext,
    mut parent: Document,
    admitted_at_ms: i64,
) -> Result<GuardRef, ApplyError> {
    let invalid = || {
        ApplyError::Domain(SandboxStoreError::InvalidTransaction(
            "invalid initial Sandbox create authority",
        ))
    };
    let lease = &ctx.lease;
    if !matches!(ctx.resource, OperationResource::Sandbox)
        || ctx.sandbox_id != sandbox.id
        || sandbox.status != SandboxStatus::Provisioning
        || parent.get_str("_id").ok() != Some(sandbox.id.as_str())
        || parent.get_str("owner").ok() != Some(sandbox.owner.as_str())
        || parent.get_str("status").ok() != Some("provisioning")
        || !matches!(
            lease.op_kind,
            MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
        )
        || lease.phase != OpExecPhase::Executing
        || lease.op_fence != 1
        || lease.originating_fence() != 1
        || lease.op_id.is_empty()
        || lease.owner_member.is_empty()
        || lease.lease_until_ms <= admitted_at_ms
        || lease.deadline_at_ms <= lease.lease_until_ms
        || ctx.owner_epoch == 0
        || ctx.runtime_generation == 0
        || ctx.attempt != 0
    {
        return Err(invalid());
    }
    let QuiescenceTarget::Allocation { allocation_id, .. } = &ctx.quiescence_target else {
        return Err(invalid());
    };
    if allocation_id.is_empty() {
        return Err(invalid());
    }

    parent.extend(doc! {
        "op_lease": serialize_to_document(lease).map_err(|_| invalid())?,
        "shard_id": i32::from(sandbox_shard_id(sandbox.id.as_str())),
        "owner_epoch": signed(ctx.owner_epoch, "owner_epoch").map_err(|_| invalid())?,
        "runtime_generation": signed(ctx.runtime_generation, "runtime_generation")
            .map_err(|_| invalid())?,
        "op_quiescence_target": serialize_to_document(&ctx.quiescence_target)
            .map_err(|_| invalid())?,
    });
    store
        .sandboxes
        .insert_one(parent)
        .session(&mut *tx)
        .await
        .map_err(ApplyError::Driver)?;
    let guard = create_guard(sandbox, ctx);
    store
        .outbox_debts()
        .put_guard(tx, &guard.origin, &guard.mint_key, admitted_at_ms)
        .await
        .map_err(debt_error)
}

/// Add these fields to the guarded Failed publication in the transaction
/// holding the owner admission fence.
pub(in crate::store) fn create_slot_release(
    ctx: &OperationContext,
) -> Result<Document, ApplyError> {
    if !matches!(ctx.resource, OperationResource::Sandbox)
        || ctx.lease.phase != OpExecPhase::FencingRollback
        || !matches!(
            ctx.lease.op_kind,
            MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
        )
        || ctx.lease.op_id.is_empty()
        || ctx.lease.originating_fence() == 0
        || ctx.lease.originating_fence() > ctx.lease.op_fence
    {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    let origin = OwnerSlotReleaseOrigin {
        op_id: Some(ctx.lease.op_id.clone()),
        op_fence: ctx.lease.originating_fence(),
    };
    Ok(doc! {
        "owner_slot_released": true,
        "owner_slot_release_origin": serialize_to_document(&origin)
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?,
    })
}

/// Discharge the same prepared mint after the exact guarded Active write.
pub(in crate::store) async fn settle_create_guard(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    sandbox: &Sandbox,
    ctx: &OperationContext,
    prepared: PreparedMintIdentity,
) -> Result<GuardOutcome, ApplyError> {
    store
        .outbox_debts()
        .settle_guard(
            tx,
            &create_guard(sandbox, ctx),
            &Op1SuccessAuthority { prepared },
        )
        .await
        .map_err(debt_error)
}

/// Publish debts after the guarded Failed write and before the transaction
/// that settled startup commands and released the owner slot commits.
pub(in crate::store) async fn record_create_rollback_debts(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    sandbox: &Sandbox,
    ctx: &OperationContext,
    now_ms: i64,
) -> Result<GuardOutcome, ApplyError> {
    let home = sandbox
        .lifecycle
        .home
        .as_deref()
        .map(rollback_home)
        .transpose()?
        .flatten();
    let writer = store.outbox_debts();
    let guard = create_guard(sandbox, ctx);
    let result = writer
        .activate_guard(tx, &guard, &Op1RollbackAuthority, now_ms)
        .await
        .map_err(debt_error)?;
    if let Some(home) = home {
        writer
            .upsert_pending(tx, &guard.origin, &[home], now_ms)
            .await
            .map_err(debt_error)?;
    }
    Ok(result)
}

fn rollback_home(home: &SandboxHome) -> Result<Option<PendingIntent>, ApplyError> {
    if home.released {
        return Ok(None);
    }
    if let Some(receipt) = &home.receipt {
        let (allocation_id, allocation_uid) = match &receipt.native_authority {
            Some(native) => (
                native.claim.sandbox_name.as_ref().ok_or_else(|| {
                    ApplyError::Domain(SandboxStoreError::Corrupt(
                        "create rollback native home lacks its member identity".into(),
                    ))
                })?,
                &native.sandbox_uid,
            ),
            None => (&receipt.storage_reference, &receipt.storage_generation),
        };
        return Ok(Some(PendingIntent::HomeStorageRelease(Box::new(
            HomeTarget {
                allocation_id: allocation_id.clone(),
                allocation_uid: allocation_uid.clone(),
                home: home.request.clone(),
                receipt: Some(receipt.clone()),
            },
        ))));
    }
    let native = home.native_pool.as_ref().ok_or_else(|| {
        ApplyError::Domain(SandboxStoreError::Corrupt(
            "create rollback home lacks its allocation authority".into(),
        ))
    })?;
    let cleanup = native.cleanup.clone().unwrap_or_else(|| NativePoolCleanup {
        request: native.request.clone(),
        claim: native.claim.clone(),
        members: Vec::new(),
    });
    Ok(Some(PendingIntent::HomeReservationRelease(Box::new(
        cleanup,
    ))))
}

fn create_guard(sandbox: &Sandbox, ctx: &OperationContext) -> GuardRef {
    let origin = Origin {
        resource: DebtResource::Sandbox(sandbox.id.clone()),
        sandbox_id: sandbox.id.clone(),
        owner_id: sandbox.owner.clone(),
        op_id: ctx.lease.op_id.clone(),
        op_fence: ctx.lease.originating_fence(),
        write_fence: ctx.lease.op_fence,
    };
    GuardRef {
        debt_key: origin.debt_key(CompensationDebtKind::CredentialRevoke),
        mint_key: ctx.keys().credential_issuance_key(),
        origin,
    }
}

fn debt_error(error: WriterError) -> ApplyError {
    match error {
        WriterError::Mongo(error) => ApplyError::Driver(error),
        WriterError::StaleFence | WriterError::Superseded => {
            ApplyError::Domain(SandboxStoreError::Conflict)
        }
        error => ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())),
    }
}

/// Commit this write before notifying the provider. An ambiguous commit
/// grants dispatch only after the exact marker is read back under the lease.
pub(in crate::store) async fn record_create_allocation_dispatch(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    ctx: &OperationContext,
) -> Result<TransitionOutcome, ApplyError> {
    let intent = cold_allocation_dispatch(ctx).map_err(ApplyError::Domain)?;
    let authority = sandbox_phase_filter("provisioning", ctx, OpExecPhase::Executing, true)
        .map_err(ApplyError::Domain)?;
    let envelope = doc! {
        "$and": [
            authority,
            {"$expr": {"$and": [
                {"$in": [{"$type": "$record.runtime"}, ["missing", "null"]]},
                {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
                {"$or": [
                    {"$eq": [{"$type": "$op_create_allocation_dispatch"}, "missing"]},
                    {"$eq": ["$op_create_allocation_dispatch", {"$literal": &intent}]},
                ]},
            ]}},
        ],
    };
    let update = doc! {"$set": {ALLOCATION_DISPATCH: intent}};
    transition_with_fence_where(
        &store.sandboxes,
        tx,
        ctx.sandbox_id.as_str(),
        ctx.lease.op_fence,
        "provisioning",
        envelope,
        update,
    )
    .await
    .map_err(|error| match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(_) => ApplyError::Domain(SandboxStoreError::Conflict),
    })
}

/// A missing flag establishes no dispatch only while the exact pre-binding
/// lease and parent are still current. A malformed marker fails closed.
pub(in crate::store) async fn create_allocation_dispatch_recorded(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    ctx: &OperationContext,
) -> Result<bool, ApplyError> {
    let intent = cold_allocation_dispatch(ctx).map_err(ApplyError::Domain)?;
    let authority = sandbox_phase_filter("provisioning", ctx, ctx.lease.phase, true)
        .map_err(ApplyError::Domain)?;
    let parent = store
        .sandboxes
        .find_one(doc! {"$and": [authority,
            {"$expr": {"$in": [{"$type": "$record.runtime"}, ["missing", "null"]]}}
        ]})
        .projection(doc! {ALLOCATION_DISPATCH: 1})
        .session(tx)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    match parent.get(ALLOCATION_DISPATCH) {
        None => Ok(false),
        Some(mongodb::bson::Bson::Document(recorded)) if recorded == &intent => Ok(true),
        _ => Err(ApplyError::Domain(SandboxStoreError::Corrupt(
            "create allocation dispatch identity changed".into(),
        ))),
    }
}

fn cold_allocation_dispatch(ctx: &OperationContext) -> Result<Document, SandboxStoreError> {
    let invalid = || SandboxStoreError::InvalidTransaction("invalid cold allocation dispatch");
    let QuiescenceTarget::Allocation {
        allocation_id,
        claim: None,
        controller: None,
    } = &ctx.quiescence_target
    else {
        return Err(invalid());
    };
    if ctx.lease.op_kind != MajorOpKind::ProvisionSandbox
        || !matches!(ctx.resource, OperationResource::Sandbox)
        || ctx.lease.op_id.is_empty()
        || ctx.lease.originating_fence() == 0
        || ctx.lease.originating_fence() > ctx.lease.op_fence
        || ctx.runtime_generation == 0
        || allocation_id
            != &layer2_core::operation_keys::DeterministicKeyTree::runtime_allocation_name(
                ctx.sandbox_id.as_str(),
            )
    {
        return Err(invalid());
    }
    Ok(doc! {
        "op_id": &ctx.lease.op_id,
        "origin_fence": signed(ctx.lease.originating_fence(), "origin_fence")
            .map_err(SandboxStoreError::Corrupt)?,
        "allocation_id": allocation_id,
        "runtime_generation": signed(ctx.runtime_generation, "runtime_generation")
            .map_err(SandboxStoreError::Corrupt)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::SandboxId;

    fn cold_create() -> OperationContext {
        let sandbox_id = SandboxId("sbx_fixture_create".into());
        OperationContext {
            lease: ActiveOpLease::successor(
                None,
                "fixture-create".into(),
                MajorOpKind::ProvisionSandbox,
                "fixture-member".into(),
                0,
            )
            .unwrap(),
            quiescence_target: QuiescenceTarget::Allocation {
                allocation_id: format!("sbx-{sandbox_id}"),
                claim: None,
                controller: None,
            },
            sandbox_id,
            resource: OperationResource::Sandbox,
            owner_epoch: 1,
            runtime_generation: 1,
            attempt: 0,
        }
    }

    #[test]
    fn create_dispatch_and_slot_release_keep_the_original_fence() {
        let original = cold_create();
        let dispatch = cold_allocation_dispatch(&original).unwrap();
        assert_eq!(
            dispatch,
            doc! {
                "op_id": "fixture-create",
                "origin_fence": 1_i64,
                "allocation_id": "sbx-sbx_fixture_create",
                "runtime_generation": 1_i64,
            }
        );
        let mut successor = original.clone();
        successor.lease = original
            .lease
            .take_over("fixture-successor".into(), 6_000)
            .unwrap();
        assert_eq!(cold_allocation_dispatch(&successor).unwrap(), dispatch);
        assert!(create_slot_release(&successor).is_err());
        successor.lease.phase = OpExecPhase::FencingRollback;
        let release = create_slot_release(&successor).ok().unwrap();
        assert_eq!(
            release,
            doc! {
                "owner_slot_released": true,
                "owner_slot_release_origin": {"op_id": "fixture-create", "op_fence": 1_i64},
            }
        );
        successor.sandbox_id = SandboxId("sbx_other".into());
        assert!(cold_allocation_dispatch(&successor).is_err());
    }
}
