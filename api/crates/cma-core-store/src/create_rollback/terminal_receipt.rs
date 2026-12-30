//! Read the terminal rollback under its persisted operation and receipt.
use super::{
    cold_home_dispatch, unavailable, ClientSession, Confirmed, Document, MajorOpKind,
    MongoSandboxStore, SandboxStatus, HOME_DISPATCH,
};
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::sandbox::worker::native_create::RollbackHome;
use crate::store::warm_pools_v2::adapter_contract::DetachedHomeAuthority;
use crate::store::warm_pools_v2::detached_home::DETACHED_AUTHORITY;
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, OpExecPhase},
    Sandbox, SandboxHome, SandboxStoreError,
};
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use mongodb::{
    bson::{self, doc, Bson},
    options::ReadConcern,
};

pub(super) fn predicate(mut replay: Document) -> Document {
    // The receipt digest does not prove the current rollback status and phase.
    replay.insert(
        "$expr",
        doc! {"$and": [
            {"$eq": ["$status", SandboxStatus::Failed.as_str()]},
            {"$eq": ["$record.status", SandboxStatus::Failed.as_str()]},
            {"$eq": ["$op_lease.phase", "fencing_rollback"]},
        ]},
    );
    replay
}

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

pub(super) fn status(row: &Document) -> Result<SandboxStatus, SandboxStoreError> {
    let invalid = || SandboxStoreError::Corrupt("invalid Sandbox status".into());
    let Some(value @ Bson::String(top_level)) = row.get("status") else {
        return Err(invalid());
    };
    let record_status = row
        .get_document("record")
        .and_then(|record| record.get_str("status"))
        .map_err(|_| SandboxStoreError::Corrupt("invalid Sandbox record status".into()))?;
    if top_level.as_str() != record_status {
        return Err(SandboxStoreError::Corrupt(
            "Sandbox query status disagrees with its record".into(),
        ));
    }
    bson::deserialize_from_bson(value.clone()).map_err(|_| invalid())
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

pub(super) fn bind_rollback_home(
    failed: &mut Sandbox,
    kind: MajorOpKind,
    observed_home: Option<RollbackHome>,
    detached_home: Option<&DetachedHomeAuthority>,
    claim_cleanup: Option<&NativePoolCleanup>,
) -> Result<(), SandboxStoreError> {
    if let Some(detached) = detached_home {
        if kind != MajorOpKind::ProvisionSandbox || observed_home.is_some() {
            return Err(SandboxStoreError::Conflict);
        }
        let origin = detached
            .home_receipt
            .native_authority
            .as_deref()
            .ok_or(SandboxStoreError::Conflict)?;
        match failed.lifecycle.home.as_deref_mut() {
            None => {
                failed.lifecycle.home = Some(Box::new(SandboxHome {
                    request: detached.home_attachment.request.clone(),
                    receipt: Some(detached.home_receipt.clone()),
                    released: false,
                    native_pool: None,
                }));
            }
            Some(home)
                if !home.released && home.native_pool.is_none() && home.receipt.is_none() =>
            {
                if home.request != detached.home_attachment.request {
                    return Err(SandboxStoreError::Conflict);
                }
                home.bind(detached.home_receipt.clone())
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            }
            Some(home)
                if !home.released
                    && home.native_pool.is_none()
                    && home.receipt.as_ref() == Some(&detached.home_receipt) => {}
            Some(_) => return Err(SandboxStoreError::Conflict),
        }
        let cleanup = claim_cleanup.ok_or(SandboxStoreError::Conflict)?;
        if cleanup.claim.as_ref() != Some(&origin.claim)
            || !cleanup
                .members
                .iter()
                .any(|m| m.name == detached.sandbox_name && m.uid == origin.sandbox_uid)
        {
            return Err(SandboxStoreError::Conflict);
        }
        return Ok(());
    }
    let unreconciled_home = failed
        .lifecycle
        .home
        .as_deref_mut()
        .filter(|home| !home.released && home.receipt.is_none() && home.native_pool.is_none());
    match (unreconciled_home, observed_home) {
        (Some(home), Some(RollbackHome::Observed(receipt))) => home
            .bind(*receipt)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?,
        (Some(_), Some(RollbackHome::Outstanding)) => {}
        (Some(home), None) => home.released = true,
        (None, Some(_)) => return Err(SandboxStoreError::Conflict),
        (None, None) => {}
    }
    if let Some(cleanup) = claim_cleanup {
        let native = failed
            .lifecycle
            .home
            .as_deref_mut()
            .and_then(|home| home.native_pool.as_deref_mut())
            .filter(|native| cleanup.request == native.request)
            .ok_or(SandboxStoreError::Conflict)?;
        native.cleanup = Some(cleanup.clone());
    }
    Ok(())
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

pub(super) fn validate_cleanup<'a>(
    row: &'a Document,
    kind: MajorOpKind,
    cleanup: Option<&NativePoolCleanup>,
) -> Result<Option<(&'static str, &'a Document)>, SandboxStoreError> {
    let detached_v2 = kind == MajorOpKind::ProvisionSandbox && row.contains_key(DETACHED_AUTHORITY);
    let Some(cleanup) = cleanup else {
        return if kind == MajorOpKind::ClaimPreparedSandbox || detached_v2 {
            Err(SandboxStoreError::Conflict)
        } else {
            Ok(None)
        };
    };
    let (path, recorded) = if kind == MajorOpKind::ClaimPreparedSandbox || detached_v2 {
        let path = crate::store::native_prepared::PREPARED_CLAIM_CLEANUP;
        (path, row.get_document(path))
    } else {
        (
            "op_create_provider_posts.claim.claim_cleanup",
            row.get_document("op_create_provider_posts")
                .and_then(|posts| posts.get_document("claim"))
                .and_then(|claim| claim.get_document("claim_cleanup")),
        )
    };
    let recorded = recorded.map_err(|_| SandboxStoreError::Conflict)?;
    let expected = mongodb::bson::serialize_to_document(cleanup)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    if recorded == &expected {
        Ok(Some((path, recorded)))
    } else {
        Err(SandboxStoreError::Conflict)
    }
}

#[cfg(test)]
#[path = "unknown_commit_tests.rs"]
mod tests;
