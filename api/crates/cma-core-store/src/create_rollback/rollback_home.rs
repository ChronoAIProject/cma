//! Read the terminal rollback under its persisted operation and receipt.

use super::home_dispatch::{
    cold_home_dispatch, single_home_dispatch, unbound_original, HOME_DISPATCH,
};
use super::rollback_home_rules::{
    detached_rollback_matches, rollback_authority_route, rollback_home_custody,
    rollback_marker_matches, rollback_original_matches, rollback_reads_original, AuthorityRoute,
    DetachedRollbackHome, RollbackHomeCustody, StoredDocument, StoredHome,
};
use super::terminal_receipt::{
    confirm_terminal_replay, CreateRollbackState, RollbackRecordDecoder, DETACHED_AUTHORITY,
};
use super::DetachedHomeAuthority;
use crate::sandbox_storage::operation_readback::OperationCommitReadback;
use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext};
use layer2_core::sandbox::{lifecycle::ActiveOpLease, Sandbox, SandboxHome, SandboxStoreError};
use layer3_adapter::agent_sandbox::NativePoolCleanup;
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
    // formal: blocked — Name the answer of each settled state. | cross-crate type Confirmed | Only a state that continues needs a transaction. | rollback_home::an_uncertain_rollback_is_confirmed_from_its_row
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
    let route = rollback_authority_route(
        stored_document(persisted, DETACHED_AUTHORITY),
        detached_home,
    )
    .ok_or(SandboxStoreError::Conflict)?;
    if let AuthorityRoute::Compare { stored, expected } = route {
        let actual: DetachedHomeAuthority = bson::deserialize_from_document(stored.clone())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        return require(detached_rollback_matches(
            &actual,
            expected,
            persisted.get(HOME_DISPATCH),
            failed_home.map(|home| DetachedRollbackHome {
                released: home.released,
                has_native_pool: home.native_pool.is_some(),
                receipt: home.receipt.as_ref(),
            }),
            &expected.home_receipt,
            |stored, expected| stored == expected,
            |held, receipt| held == receipt,
        ));
    }
    let home = parent.lifecycle.home.as_deref();
    let custody =
        rollback_home_custody(home.map(stored_home), failed_home.map(|home| home.released));
    let expected = match (custody, home) {
        (RollbackHomeCustody::Unbound { .. }, Some(home)) => {
            if rollback_reads_original(ctx.lease.op_kind, custody) {
                require(rollback_original_matches(
                    unbound_original(persisted, ctx)?,
                    failed_home.and_then(|home| home.receipt.as_ref()),
                    |answer, receipt| *receipt == answer.home().receipt,
                ))?;
            }
            let plain = cold_home_dispatch(ctx, &home.request)?;
            let single = single_home_dispatch(plain.clone());
            Some((plain, single))
        }
        _ => None,
    };
    require(rollback_marker_matches(
        custody,
        stored_document(persisted, HOME_DISPATCH),
        expected.as_ref().map(|(plain, single)| (plain, single)),
        |stored, form| stored == form,
    ))
}

// formal: blocked — Name the stored BSON type of one field. | BSON Document | Decided by create_rollback::rollback_home_rules::rollback_authority_route from this name. | rollback_home::a_rollback_keeps_the_home_that_its_row_proves
fn stored_document<'a>(row: &'a Document, field: &str) -> StoredDocument<&'a Document> {
    match row.get(field) {
        None => StoredDocument::Missing,
        Some(Bson::Document(document)) => StoredDocument::Document(document),
        Some(_) => StoredDocument::Other,
    }
}

// formal: no decision — Record the presence of each attachment.
fn stored_home(home: &SandboxHome) -> StoredHome {
    StoredHome {
        released: home.released,
        has_receipt: home.receipt.is_some(),
        has_native_pool: home.native_pool.is_some(),
    }
}
