//! Read the terminal rollback under its persisted operation and receipt.
use super::{
    cold_home_dispatch, ClientSession, Confirmed, Document, MongoSandboxStore, HOME_DISPATCH,
};
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::warm_pools_v2::adapter_contract::DetachedHomeAuthority;
use crate::store::warm_pools_v2::detached_home::DETACHED_AUTHORITY;
use cma_core_store::create_rollback::detached_checkpoint::detached_home_matches;
use cma_core_store::create_rollback::terminal_home::{
    terminal_detached_home, terminal_home_ack_matches, terminal_home_dispatch_matches,
    terminal_home_read, TerminalDetachedHome, TerminalDetachedStep, TerminalHomeAck,
    TerminalHomeDispatch, TerminalHomeParent, TerminalHomeRead,
};
pub(super) use cma_core_store::create_rollback::terminal_receipt::{
    bind_rollback_home, predicate, status, validate_cleanup,
};
use cma_core_store::create_rollback::terminal_receipt::{
    confirm_terminal_replay, CreateRollbackState, RollbackRecordDecoder,
};
use cma_operation_runner::fenced_timeout::provision_store_rules::ColdHomeMarker;
use layer2_core::sandbox::{lifecycle::ActiveOpLease, Sandbox, SandboxStoreError};
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use layer3_adapter::{
    observe_prepared_volume_receipt, same_prepared_volume_receipt, HomeVolumeReceipt,
};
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

// formal: blocked — Compare the original retained and accepted Home receipts. | Provider receipt traversal | terminal_home_ack_matches and same_prepared_volume_receipt compare both original observations. | store::sandbox_admission::atomic_create::terminal::replay::tests::accepted_rollback_home_uses_the_original_receipts
fn matches_retained_rollback_home_receipt(
    retained: Option<&HomeVolumeReceipt>,
    observed: &HomeVolumeReceipt,
) -> bool {
    let retained = retained.map(observe_prepared_volume_receipt);
    let observed = observe_prepared_volume_receipt(observed);
    terminal_home_ack_matches(
        TerminalHomeAck::Accepted {
            retained: retained.as_ref(),
            observed: &observed,
        },
        same_prepared_volume_receipt,
    )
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
    match terminal_detached_home(TerminalDetachedHome::Stored {
        row: persisted.get(DETACHED_AUTHORITY),
        expected: detached_home,
    }) {
        TerminalDetachedStep::Ordinary => {}
        TerminalDetachedStep::Conflict => return Err(SandboxStoreError::Conflict),
        TerminalDetachedStep::Decode { row, expected } => {
            let Bson::Document(doc) = row else {
                return Err(SandboxStoreError::Conflict);
            };
            let actual = bson::deserialize_from_document(doc.clone())
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            if !matches!(
                terminal_detached_home::<(), ()>(TerminalDetachedHome::Decoded {
                    matches_expected: detached_home_matches(expected, &actual),
                    has_dispatch: persisted.contains_key(HOME_DISPATCH),
                }),
                TerminalDetachedStep::CheckFailedHome
            ) {
                return Err(SandboxStoreError::Conflict);
            }
            let home = failed
                .lifecycle
                .home
                .as_deref()
                .ok_or(SandboxStoreError::Conflict)?;
            if !matches!(
                terminal_detached_home::<(), ()>(TerminalDetachedHome::FailedHome {
                    released: home.released,
                    has_native_pool: home.native_pool.is_some(),
                }),
                TerminalDetachedStep::CheckReceipt
            ) {
                return Err(SandboxStoreError::Conflict);
            }
            return if matches_retained_rollback_home_receipt(
                home.receipt.as_ref(),
                &expected.home_receipt,
            ) {
                Ok(())
            } else {
                Err(SandboxStoreError::Conflict)
            };
        }
        _ => unreachable!("a stored Home observation selects the detached row or ordinary path"),
    }
    let parent_home = parent
        .lifecycle
        .home
        .as_deref()
        .map(|home| TerminalHomeParent {
            request: &home.request,
            released: home.released,
            has_receipt: home.receipt.is_some(),
            has_native_pool: home.native_pool.is_some(),
        });
    let pending = failed
        .lifecycle
        .home
        .as_deref()
        .is_some_and(|home| !home.released);
    let request = match terminal_home_read(ctx.lease.op_kind, parent_home, pending) {
        TerminalHomeRead::Confirmed => return Ok(()),
        TerminalHomeRead::ConfirmAbsentDispatch => {
            return if persisted.contains_key(HOME_DISPATCH) {
                Err(SandboxStoreError::Conflict)
            } else {
                Ok(())
            };
        }
        TerminalHomeRead::ReadAcknowledgement(request) => {
            let observed = super::super::home_dispatch::unbound_original(persisted, ctx)?;
            let retained = failed
                .lifecycle
                .home
                .as_ref()
                .and_then(|home| home.receipt.as_ref());
            let valid = match observed {
                Some(crate::store::HomeDispatch::Accepted(ack)) => {
                    matches_retained_rollback_home_receipt(retained, &ack.home().receipt)
                }
                Some(crate::store::HomeDispatch::Observe) => terminal_home_ack_matches(
                    TerminalHomeAck::Observe,
                    same_prepared_volume_receipt,
                ),
                _ => terminal_home_ack_matches(
                    TerminalHomeAck::Other {
                        has_retained_receipt: retained.is_some(),
                    },
                    same_prepared_volume_receipt,
                ),
            };
            if !valid {
                return Err(SandboxStoreError::Conflict);
            }
            request
        }
        TerminalHomeRead::CheckDispatch(request) => request,
    };
    let expected = cold_home_dispatch(ctx, request)?;
    let stored = if !persisted.contains_key(HOME_DISPATCH) {
        TerminalHomeDispatch::Absent
    } else if pending
        && persisted.get_document(HOME_DISPATCH).is_ok_and(|marker| {
            matches!(
                super::super::home_dispatch::observed_cold_home_marker(&expected, marker),
                ColdHomeMarker::Legacy | ColdHomeMarker::SingleSend
            )
        })
    {
        TerminalHomeDispatch::Exact
    } else {
        TerminalHomeDispatch::Other
    };
    if !terminal_home_dispatch_matches(pending, stored) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

#[cfg(test)]
#[path = "unknown_commit_tests.rs"]
mod tests;
