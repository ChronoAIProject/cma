//! Read the terminal rollback under its persisted operation and receipt.

use super::home_dispatch::{
    cold_home_dispatch, home_dispatch_matches, unbound_original, HomeDispatch, HOME_DISPATCH,
};
use super::rollback_home_rules::{
    detached_rollback_matches, rollback_authority_route, rollback_home_custody,
    rollback_marker_matches, rollback_original_matches, rollback_reads_original, AuthorityRoute,
    DetachedRollbackHome, RollbackHomeCustody, RollbackMarker, RollbackOriginal, StoredAuthority,
    StoredHome,
};
use super::terminal_receipt::{
    confirm_terminal_replay, CreateRollbackState, RollbackRecordDecoder, DETACHED_AUTHORITY,
};
use super::DetachedHomeAuthority;
use crate::sandbox_storage::operation_readback::OperationCommitReadback;
use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext};
use layer2_core::sandbox::{lifecycle::ActiveOpLease, Sandbox, SandboxHome, SandboxStoreError};
use layer3_adapter::{agent_sandbox::NativePoolCleanup, HomeVolumeReceipt};
use mongodb::bson::{self, Bson, Document};
use mongodb::ClientSession;

/// Confirm an uncertain commit from the retained terminal row.
// formal: blocked — Read the same predicate after the uncertain commit. | MongoDB driver and async trait | Decided by create_rollback::terminal_custody::create_terminal_custody. | rollback_home::an_uncertain_rollback_is_confirmed_from_its_row
pub async fn confirm_unknown_rollback(
    records: &impl OperationCommitReadback,
    session: &ClientSession,
    expected: &ActiveOpLease,
    replay: &Document,
    cleanup: Option<&NativePoolCleanup>,
    error: mongodb::error::Error,
    decoder: RollbackRecordDecoder,
) -> Result<Confirmed<()>, SandboxStoreError> {
    let row = records
        .read_operation_commit(session, replay.clone(), error)
        .await?;
    confirm_rollback_replay(&row, expected, cleanup, decoder)
}

// formal: blocked — Name the confirmed terminal row as a replay. | BSON | Decided by create_rollback::terminal_custody::create_terminal_custody. | rollback_home::an_uncertain_rollback_is_confirmed_from_its_row
pub fn confirm_rollback_replay(
    row: &Document,
    expected: &ActiveOpLease,
    cleanup: Option<&NativePoolCleanup>,
    decoder: RollbackRecordDecoder,
) -> Result<Confirmed<()>, SandboxStoreError> {
    confirm_terminal_replay(row, expected, cleanup, decoder)?;
    Ok(Confirmed::Replayed(()))
}

impl CreateRollbackState {
    /// The answer of a rollback that needs no transaction.
    // formal: no decision — Rename each settled state.
    pub fn settled(self) -> Option<Confirmed<()>> {
        match self {
            Self::Continue => None,
            Self::Superseded => Some(Confirmed::Superseded),
            Self::StaleFence => Some(Confirmed::StaleFence),
            Self::Replayed => Some(Confirmed::Replayed(())),
        }
    }
}

/// Refuse a rollback whose failed Home is not the Home that the row proves.
// formal: blocked — Observe the stored authority, markers and both Homes. | BSON, Sandbox aggregate and the provider's receipt type | Decided by create_rollback::rollback_home_rules::rollback_authority_route, create_rollback::rollback_home_rules::detached_rollback_matches, create_rollback::rollback_home_rules::rollback_home_custody, create_rollback::rollback_home_rules::rollback_reads_original, create_rollback::rollback_home_rules::rollback_original_matches and create_rollback::rollback_home_rules::rollback_marker_matches. | rollback_home::a_rollback_keeps_the_home_that_its_row_proves
pub fn verify_rollback_home(
    persisted: &Document,
    parent: &Sandbox,
    failed: &Sandbox,
    ctx: &OperationContext,
    detached_home: Option<&DetachedHomeAuthority>,
) -> Result<(), SandboxStoreError> {
    let require = |matches: bool| matches.then_some(()).ok_or(SandboxStoreError::Conflict);
    let failed_home = failed.lifecycle.home.as_deref();
    let stored = match persisted.get(DETACHED_AUTHORITY) {
        None => StoredAuthority::Missing,
        Some(Bson::Document(_)) => StoredAuthority::Document,
        Some(_) => StoredAuthority::Other,
    };
    let route = rollback_authority_route(stored, detached_home.is_some())
        .ok_or(SandboxStoreError::Conflict)?;
    if route == AuthorityRoute::Compare {
        let (Some(expected), Ok(stored)) =
            (detached_home, persisted.get_document(DETACHED_AUTHORITY))
        else {
            return Err(SandboxStoreError::Conflict);
        };
        let actual: DetachedHomeAuthority = bson::deserialize_from_document(stored.clone())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        return require(detached_rollback_matches(
            actual == *expected,
            persisted.contains_key(HOME_DISPATCH),
            failed_home.map(|home| DetachedRollbackHome {
                released: home.released,
                has_native_pool: home.native_pool.is_some(),
                receipt_matches: home.receipt.as_ref() == Some(&expected.home_receipt),
            }),
        ));
    }
    let home = parent.lifecycle.home.as_deref();
    let pending = failed_home.is_some_and(|home| !home.released);
    let custody = rollback_home_custody(home.map(stored_home), pending);
    let expected = match (custody, home) {
        (RollbackHomeCustody::Unbound { .. }, Some(home)) => {
            if rollback_reads_original(ctx.lease.op_kind, pending) {
                let receipt = failed_home.and_then(|home| home.receipt.as_ref());
                let original = rollback_original(unbound_original(persisted, ctx)?, receipt);
                require(rollback_original_matches(original, receipt.is_some()))?;
            }
            Some(cold_home_dispatch(ctx, &home.request)?)
        }
        _ => None,
    };
    require(rollback_marker_matches(
        custody,
        rollback_marker(persisted, expected.as_ref()),
    ))
}

// formal: no decision — Record the presence of each attachment.
fn stored_home(home: &SandboxHome) -> StoredHome {
    StoredHome {
        released: home.released,
        has_receipt: home.receipt.is_some(),
        has_native_pool: home.native_pool.is_some(),
    }
}

// formal: blocked — Compare the recorded answer with the receipt of the failed Home. | the provider's receipt type | The observation is judged by create_rollback::rollback_home_rules::rollback_original_matches. | rollback_home::a_rollback_keeps_the_home_that_its_row_proves
fn rollback_original(
    dispatch: Option<HomeDispatch>,
    receipt: Option<&HomeVolumeReceipt>,
) -> RollbackOriginal {
    match dispatch {
        Some(HomeDispatch::Accepted(ack)) => RollbackOriginal::Answered {
            receipt_matches: receipt == Some(&ack.home().receipt),
        },
        Some(HomeDispatch::Observe) => RollbackOriginal::Unanswered,
        Some(HomeDispatch::First) | None => RollbackOriginal::Unproven,
    }
}

// formal: blocked — Compare the stored marker with the exact request. | BSON | The observation is judged by create_rollback::rollback_home_rules::rollback_marker_matches. | rollback_home::a_rollback_keeps_the_home_that_its_row_proves
fn rollback_marker(row: &Document, expected: Option<&Document>) -> RollbackMarker {
    if !row.contains_key(HOME_DISPATCH) {
        return RollbackMarker::Missing;
    }
    let original = expected.is_some_and(|expected| {
        row.get_document(HOME_DISPATCH)
            .is_ok_and(|marker| home_dispatch_matches(marker, expected))
    });
    if original {
        RollbackMarker::Original
    } else {
        RollbackMarker::Other
    }
}
