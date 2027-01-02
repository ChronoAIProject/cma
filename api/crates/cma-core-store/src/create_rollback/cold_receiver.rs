//! Qualify the native receiver of a cold Create from its stored row.

use super::cold_receiver_rules::{
    cold_receiver, has_cold_receiver, home_was_dispatched, receiver_marker, receiver_parent,
    HomeDispatchRead, ReceiverClaim, ReceiverHome, ReceiverPool, ReceiverReceipt, ReceiverRuntime,
    ReceiverVerdict,
};
use super::create_allocation_dispatch::cold_allocation_dispatch_forms;
use super::home_dispatch::{cold_home_dispatch, single_home_dispatch, HOME_DISPATCH};
use super::home_dispatch_rules::home_marker;
use super::terminal_receipt::DETACHED_AUTHORITY;
use cma_operation_runner::fenced_timeout::OperationContext;
use layer2_core::sandbox::{Sandbox, SandboxStoreError};
use layer3_adapter::agent_sandbox::{NativePoolClaim, NativePoolClaimRequest};
use mongodb::bson::{Bson, Document};

/// Stored marker of the first provider send of a cold allocation.
pub const ALLOCATION_DISPATCH: &str = "op_create_allocation_dispatch";

/// The caller's decoder of a Sandbox row.
pub trait CreateReceiverRecords {
    fn read_sandbox(row: &Document) -> Result<Sandbox, SandboxStoreError>;
}

/// Decode a Create in rollback and say whether its Home request was sent.
// formal: blocked — Observe the stored marker of the decoded Home. | BSON and Sandbox aggregate | Decided by create_rollback::home_dispatch_rules::home_marker and create_rollback::cold_receiver_rules::home_was_dispatched. | cold_receiver::a_rollback_reads_both_forms_of_its_home_marker
pub fn rollback_create_from_row<R: CreateReceiverRecords>(
    ctx: &OperationContext,
    row: &Document,
) -> Result<(Sandbox, bool), SandboxStoreError> {
    let sandbox = R::read_sandbox(row)?;
    let read = match (row.get(HOME_DISPATCH), sandbox.lifecycle.home.as_deref()) {
        (None, _) => HomeDispatchRead::Missing,
        (Some(Bson::Document(_)), None) => HomeDispatchRead::Marker(None),
        (Some(Bson::Document(marker)), Some(home)) => {
            let plain = cold_home_dispatch(ctx, &home.request)?;
            HomeDispatchRead::Marker(Some(home_marker(
                Some(marker),
                &plain,
                &single_home_dispatch(plain.clone()),
                |stored, form| stored == form,
            )))
        }
        (Some(_), _) => HomeDispatchRead::Other,
    };
    let dispatched = home_was_dispatched(read).map_err(|()| SandboxStoreError::Conflict)?;
    Ok((sandbox, dispatched))
}

/// Decode only the row held by the receiver observation for this phase.
// formal: blocked — Select the decoder of the held phase. | BSON and Sandbox aggregate | Decided by create_rollback::cold_receiver_rules::receiver_parent. | cold_receiver::a_rollback_reads_both_forms_of_its_home_marker
pub fn create_receiver_from_row<R: CreateReceiverRecords>(
    ctx: &OperationContext,
    row: &Document,
) -> Result<Sandbox, SandboxStoreError> {
    receiver_parent(
        ctx.lease.phase,
        || R::read_sandbox(row),
        || rollback_create_from_row::<R>(ctx, row),
    )
}

/// Return the Sandbox only when its row proves the native receiver of this Create.
// formal: blocked — Compare the stored marker before the row is decoded. | BSON and Sandbox aggregate | Decided by create_rollback::cold_receiver_rules::has_cold_receiver, create_rollback::cold_receiver_rules::receiver_marker and create_rollback::cold_receiver_rules::cold_receiver. | cold_receiver::a_receiver_needs_the_exact_marker_and_authority
pub fn cold_create_receiver_from_row<R: CreateReceiverRecords>(
    ctx: &OperationContext,
    row: &Document,
) -> Result<Option<Sandbox>, SandboxStoreError> {
    if !has_cold_receiver(ctx.lease.op_kind) {
        return Ok(None);
    }
    let [first, second] = cold_allocation_dispatch_forms(ctx)?;
    let detached = row.contains_key(DETACHED_AUTHORITY);
    match receiver_marker(
        detached,
        row.get_document(ALLOCATION_DISPATCH).ok(),
        &first,
        &second,
        |stored, form| stored == form,
    ) {
        ReceiverVerdict::Qualified => {}
        ReceiverVerdict::Absent => return Ok(None),
        ReceiverVerdict::Contradicted => return Err(invalid_detached_authority()),
    }
    // The decoder joins a detached authority to the Home and the runtime.
    let parent = create_receiver_from_row::<R>(ctx, row)?;
    match cold_receiver(
        detached,
        receiver_home(&parent),
        receiver_runtime(&parent),
        ctx.runtime_generation,
        |held, original| held == original,
    ) {
        ReceiverVerdict::Qualified => Ok(Some(parent)),
        ReceiverVerdict::Absent => Ok(None),
        ReceiverVerdict::Contradicted => Err(invalid_detached_authority()),
    }
}

// formal: no decision — Borrow the stored Home, its receipt and its claims unchanged.
fn receiver_home(parent: &Sandbox) -> Option<ReceiverHome<'_, &NativePoolClaimRequest>> {
    let home = parent.lifecycle.home.as_deref()?;
    Some(ReceiverHome {
        released: home.released,
        receipt: home.receipt.as_ref().map(|receipt| ReceiverReceipt {
            origin: receipt
                .native_authority
                .as_deref()
                .map(|origin| receiver_claim(&origin.claim)),
        }),
        is_valid: home.validate(&parent.id).is_ok(),
        pool: home.native_pool.as_deref().map(|pool| ReceiverPool {
            cleaned: pool.cleaned,
            cleanup_recorded: pool.cleanup.is_some(),
            claim: pool.claim.as_ref().map(receiver_claim),
        }),
    })
}

// formal: no decision — Borrow the stored runtime generation and boot unchanged.
pub(crate) fn receiver_runtime(parent: &Sandbox) -> Option<ReceiverRuntime<'_>> {
    parent.runtime.as_ref().map(|runtime| ReceiverRuntime {
        provision_generation: runtime.provision_generation,
        boot_id: runtime.boot_id.as_deref(),
    })
}

// formal: no decision — Borrow the names and the request of one claim unchanged.
fn receiver_claim(claim: &NativePoolClaim) -> ReceiverClaim<'_, &NativePoolClaimRequest> {
    ReceiverClaim {
        uid: &claim.uid,
        name: &claim.name,
        sandbox_name: claim.sandbox_name.as_deref(),
        runtime_generation: claim.request.runtime_generation,
        request: &claim.request,
    }
}

// formal: no decision — Build the existing error of a contradicting detached authority.
fn invalid_detached_authority() -> SandboxStoreError {
    SandboxStoreError::Corrupt(
        "detached Create receiver authority disagrees with its allocation".into(),
    )
}
