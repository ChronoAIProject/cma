//! Read the terminal rollback under its persisted operation and receipt.
use super::{
    cold_home_dispatch, unavailable, ClientSession, Confirmed, Document, MajorOpKind,
    MongoSandboxStore, SandboxStatus, HOME_DISPATCH,
};
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::warm_pools_v2::adapter_contract::DetachedHomeAuthority;
use crate::store::warm_pools_v2::detached_home::DETACHED_AUTHORITY;
pub(super) use cma_core_store::create_rollback::terminal_receipt::{
    bind_rollback_home, predicate, status, validate_cleanup,
};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, OpExecPhase},
    Sandbox, SandboxStoreError,
};
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use mongodb::{
    bson::{self, doc, Bson},
    options::ReadConcern,
};

pub(super) async fn confirm_unknown(
    store: &MongoSandboxStore,
    session: &ClientSession,
    expected: &ActiveOpLease,
    replay: &Document,
    cleanup: Option<&NativePoolCleanup>,
    error: mongodb::error::Error,
) -> Result<Confirmed<()>, SandboxStoreError> {
    let row = store
        .read_sandbox_operation_commit(session, replay.clone(), error)
        .await?;
    confirm_replay(&row, expected, cleanup)
}

pub(super) fn confirm_replay(
    row: &Document,
    expected: &ActiveOpLease,
    cleanup: Option<&NativePoolCleanup>,
) -> Result<Confirmed<()>, SandboxStoreError> {
    let invalid = || SandboxStoreError::Corrupt("invalid settled Create rollback custody".into());
    crate::store::work_schema::require(row).map_err(SandboxStoreError::Corrupt)?;
    let status = status(row)?;
    let lease = crate::store::work_schema::sandbox_operation_lease(row)?.ok_or_else(invalid)?;
    let fence = crate::store::work_schema::sandbox_terminal_receipt_fence(row)?;
    if status != SandboxStatus::Failed
        || lease.op_id != expected.op_id
        || lease.op_kind != expected.op_kind
        || lease.op_fence != expected.op_fence
        || lease.owner_member != expected.owner_member
        || lease.phase != OpExecPhase::FencingRollback
        || fence.and_then(|fence| u64::try_from(fence).ok()) != Some(lease.op_fence)
    {
        return Err(invalid());
    }
    validate_cleanup(row, expected.op_kind, cleanup)?;
    Ok(Confirmed::Replayed(()))
}

/// Classify a terminal parent without starting a transaction or writing a row.
pub(super) async fn settled(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    ctx: &OperationContext,
    replay: &Document,
    cleanup: Option<&NativePoolCleanup>,
) -> Result<Option<Confirmed<()>>, SandboxStoreError> {
    let Some(row) = store
        .sandboxes
        .find_one(doc! {"_id": ctx.sandbox_id.as_str()})
        .read_concern(ReadConcern::majority())
        .session(&mut *session)
        .await
        .map_err(unavailable)?
    else {
        return Ok(Some(Confirmed::Superseded));
    };
    let status = status(&row)?;
    let lease = crate::store::work_schema::sandbox_operation_lease(&row)?;
    let receipt_fence = crate::store::work_schema::sandbox_terminal_receipt_fence(&row)?;
    let Some(lease) = lease else {
        return Ok(Some(Confirmed::Superseded));
    };
    if lease.op_fence != ctx.lease.op_fence {
        return Ok(Some(Confirmed::StaleFence));
    }
    if status == SandboxStatus::Provisioning {
        return Ok(None);
    }
    if status == SandboxStatus::Failed
        && lease.op_id == ctx.lease.op_id
        && lease.op_kind == ctx.lease.op_kind
        && receipt_fence.and_then(|fence| u64::try_from(fence).ok()) == Some(lease.op_fence)
        && lease.phase != OpExecPhase::FencingRollback
    {
        return Err(SandboxStoreError::Corrupt(
            "settled Create rollback has the wrong lease phase".into(),
        ));
    }
    let recorded_cleanup = validate_cleanup(&row, ctx.lease.op_kind, cleanup)?;

    // Replay still requires the validated lease, status and cleanup checkpoint.
    let mut observed = doc! {"op_lease": &row["op_lease"], "status": &row["status"]};
    if let Some((path, recorded)) = recorded_cleanup {
        observed.insert(path, recorded);
    }
    let matched = store
        .sandboxes
        .find_one(doc! {"$and": [replay.clone(), observed]})
        .read_concern(ReadConcern::majority())
        .session(session)
        .await
        .map_err(unavailable)?;
    match matched {
        Some(row) => confirm_replay(&row, &ctx.lease, cleanup).map(Some),
        None => Ok(Some(Confirmed::Superseded)),
    }
}

pub(super) fn verify_rollback_home(
    persisted: &Document,
    parent: &Sandbox,
    failed: &Sandbox,
    ctx: &OperationContext,
    detached_home: Option<&DetachedHomeAuthority>,
) -> Result<(), SandboxStoreError> {
    if let Some(raw) = persisted.get(DETACHED_AUTHORITY) {
        let Some(expected) = detached_home else {
            return Err(SandboxStoreError::Conflict);
        };
        let Bson::Document(doc) = raw else {
            return Err(SandboxStoreError::Conflict);
        };
        let actual: DetachedHomeAuthority = bson::deserialize_from_document(doc.clone())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        if actual != *expected
            || persisted.contains_key(HOME_DISPATCH)
            || failed.lifecycle.home.as_deref().is_none_or(|home| {
                home.released
                    || home.native_pool.is_some()
                    || home.receipt.as_ref() != Some(&expected.home_receipt)
            })
        {
            return Err(SandboxStoreError::Conflict);
        }
        return Ok(());
    }
    if detached_home.is_some() {
        return Err(SandboxStoreError::Conflict);
    }
    if let Some(home) = parent
        .lifecycle
        .home
        .as_deref()
        .filter(|home| !home.released && home.receipt.is_none() && home.native_pool.is_none())
    {
        let pending = failed
            .lifecycle
            .home
            .as_deref()
            .is_some_and(|home| !home.released);
        if pending && ctx.lease.op_kind == MajorOpKind::ProvisionSandbox {
            let receipt = failed
                .lifecycle
                .home
                .as_ref()
                .and_then(|home| home.receipt.as_ref());
            match super::super::home_dispatch::unbound_original(persisted, ctx)? {
                Some(crate::store::HomeDispatch::Accepted(ack))
                    if receipt == Some(&ack.home().receipt) => {}
                Some(crate::store::HomeDispatch::Accepted(_)) => {
                    return Err(SandboxStoreError::Conflict)
                }
                Some(crate::store::HomeDispatch::Observe) => {}
                _ if receipt.is_none() => return Err(SandboxStoreError::Conflict),
                _ => {}
            }
        }
        let expected = cold_home_dispatch(ctx, &home.request)?;
        if (pending
            && !persisted.get_document(HOME_DISPATCH).is_ok_and(|marker| {
                crate::store::sandbox_admission::atomic_create::home_dispatch_matches(
                    marker, &expected,
                )
            }))
            || (!pending && persisted.contains_key(HOME_DISPATCH))
        {
            return Err(SandboxStoreError::Conflict);
        }
    }
    if parent.lifecycle.home.is_none() && persisted.contains_key(HOME_DISPATCH) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

#[cfg(test)]
#[path = "unknown_commit_tests.rs"]
mod tests;
