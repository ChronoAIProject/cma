//! Read the terminal rollback under its persisted operation and receipt.
use super::{
    cold_home_dispatch, ClientSession, Confirmed, Document, MajorOpKind, MongoSandboxStore,
    HOME_DISPATCH,
};
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::warm_pools_v2::adapter_contract::DetachedHomeAuthority;
use crate::store::warm_pools_v2::detached_home::DETACHED_AUTHORITY;
pub(super) use cma_core_store::create_rollback::terminal_receipt::{
    bind_rollback_home, predicate, status, validate_cleanup,
};
use cma_core_store::create_rollback::terminal_receipt::{
    confirm_terminal_replay, CreateRollbackState, RollbackRecordDecoder,
};
use layer2_core::sandbox::{lifecycle::ActiveOpLease, Sandbox, SandboxStoreError};
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use mongodb::bson::{self, Bson};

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
    confirm_terminal_replay(row, expected, cleanup, record_decoder())?;
    Ok(Confirmed::Replayed(()))
}

fn record_decoder() -> RollbackRecordDecoder {
    RollbackRecordDecoder {
        require_schema: crate::store::work_schema::require,
        read_lease: crate::store::work_schema::sandbox_operation_lease,
    }
}

pub(super) async fn settled(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    ctx: &OperationContext,
    replay: &Document,
    cleanup: Option<&NativePoolCleanup>,
) -> Result<Option<Confirmed<()>>, SandboxStoreError> {
    let settled = store
        .core()
        .read_settled_create_rollback(
            session,
            &ctx.sandbox_id,
            &ctx.lease,
            replay,
            cleanup,
            record_decoder(),
        )
        .await?;
    Ok(match settled {
        CreateRollbackState::Continue => None,
        CreateRollbackState::Superseded => Some(Confirmed::Superseded),
        CreateRollbackState::StaleFence => Some(Confirmed::StaleFence),
        CreateRollbackState::Replayed => Some(Confirmed::Replayed(())),
    })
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
use layer2_core::sandbox::{lifecycle::OpExecPhase, SandboxStatus};
#[cfg(test)]
use mongodb::bson::doc;

#[cfg(test)]
#[path = "unknown_commit_tests.rs"]
mod tests;
