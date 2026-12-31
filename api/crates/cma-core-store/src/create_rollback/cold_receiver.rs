//! Qualify the native receiver of a cold Create from its stored row.

use super::cold_receiver_rules::{
    cold_receiver, home_was_dispatched, receiver_marker, HomeDispatchRead, ReceiverBinding,
    ReceiverClaim, ReceiverPool, ReceiverVerdict,
};
use super::create_allocation_dispatch::{cold_allocation_dispatch, cold_allocation_dispatch_forms};
use super::terminal_receipt::DETACHED_AUTHORITY;
use cma_operation_runner::fenced_timeout::OperationContext;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{Sandbox, SandboxStoreError};
use layer3_adapter::{agent_sandbox::NativePoolClaim, HomeVolumeRequest};
use mongodb::bson::{Bson, Document};

/// Stored marker of the first provider send of a cold allocation.
pub const ALLOCATION_DISPATCH: &str = "op_create_allocation_dispatch";
/// Stored marker of the Home request.
pub const HOME_DISPATCH: &str = "op_create_home_dispatch";

/// The caller's decoder of a Sandbox row.
pub trait CreateReceiverRecords {
    fn read_sandbox(row: &Document) -> Result<Sandbox, SandboxStoreError>;
}

// formal: no decision — Add the fixed tag of a Home request that is sent once.
pub fn single_home_dispatch(mut marker: Document) -> Document {
    marker.insert("single_post", true);
    marker
}

// formal: blocked — Compare the stored marker with both historical forms of the same request. | BSON | The comparison is judged by create_rollback::cold_receiver_rules::home_was_dispatched. | cold_receiver::a_rollback_reads_both_forms_of_its_home_marker
pub fn home_dispatch_matches(marker: &Document, plain: &Document) -> bool {
    marker == plain || marker == &single_home_dispatch(plain.clone())
}

// formal: blocked — Bind the Home request of the same Sandbox to the qualified allocation marker. | BSON and the provider's request digest | Decided by create_rollback::create_allocation_dispatch::rules::cold_dispatch_identity. | cold_receiver::a_rollback_reads_both_forms_of_its_home_marker
pub fn cold_home_dispatch(
    ctx: &OperationContext,
    request: &HomeVolumeRequest,
) -> Result<Document, SandboxStoreError> {
    if request.sandbox_id != ctx.sandbox_id.as_str() {
        return Err(SandboxStoreError::Conflict);
    }
    let mut marker = cold_allocation_dispatch(ctx)?;
    marker.insert("request_digest", request.computed_sha256());
    Ok(marker)
}

/// Decode a Create in rollback and say whether its Home request was sent.
// formal: blocked — Observe the stored marker of the decoded Home. | BSON and Sandbox aggregate | Decided by create_rollback::cold_receiver_rules::home_was_dispatched. | cold_receiver::a_rollback_reads_both_forms_of_its_home_marker
pub fn rollback_create_from_row<R: CreateReceiverRecords>(
    ctx: &OperationContext,
    row: &Document,
) -> Result<(Sandbox, bool), SandboxStoreError> {
    let sandbox = R::read_sandbox(row)?;
    let read = match (row.get(HOME_DISPATCH), sandbox.lifecycle.home.as_deref()) {
        (None, _) => HomeDispatchRead::Missing,
        (Some(Bson::Document(_)), None) => HomeDispatchRead::Marker {
            has_home: false,
            matches: false,
        },
        (Some(Bson::Document(marker)), Some(home)) => HomeDispatchRead::Marker {
            has_home: true,
            matches: home_dispatch_matches(marker, &cold_home_dispatch(ctx, &home.request)?),
        },
        (Some(_), _) => HomeDispatchRead::Other,
    };
    let dispatched = home_was_dispatched(read).map_err(|()| SandboxStoreError::Conflict)?;
    Ok((sandbox, dispatched))
}

/// Decode only the row held by the receiver observation for this phase.
// formal: blocked — Select the decoder of the held phase. | BSON and Sandbox aggregate | Decided by create_rollback::cold_receiver_rules::home_was_dispatched. | cold_receiver::a_rollback_reads_both_forms_of_its_home_marker
pub fn create_receiver_from_row<R: CreateReceiverRecords>(
    ctx: &OperationContext,
    row: &Document,
) -> Result<Sandbox, SandboxStoreError> {
    match ctx.lease.phase {
        OpExecPhase::Executing => R::read_sandbox(row),
        OpExecPhase::FencingRollback => {
            rollback_create_from_row::<R>(ctx, row).map(|(parent, _)| parent)
        }
    }
}

/// Return the Sandbox only when its row proves the native receiver of this Create.
// formal: blocked — Compare the stored marker before the row is decoded. | BSON and Sandbox aggregate | Decided by create_rollback::cold_receiver_rules::receiver_marker and create_rollback::cold_receiver_rules::cold_receiver. | cold_receiver::a_receiver_needs_the_exact_marker_and_authority
pub fn cold_create_receiver_from_row<R: CreateReceiverRecords>(
    ctx: &OperationContext,
    row: &Document,
) -> Result<Option<Sandbox>, SandboxStoreError> {
    if ctx.lease.op_kind != MajorOpKind::ProvisionSandbox {
        return Ok(None);
    }
    let expected = cold_allocation_dispatch_forms(ctx)?;
    let detached = row.contains_key(DETACHED_AUTHORITY);
    let marker_matches = row
        .get_document(ALLOCATION_DISPATCH)
        .is_ok_and(|marker| expected.contains(marker));
    match receiver_marker(detached, marker_matches) {
        ReceiverVerdict::Qualified => {}
        ReceiverVerdict::Absent => return Ok(None),
        ReceiverVerdict::Contradicted => return Err(invalid_detached_authority()),
    }
    // The decoder joins a detached authority to the Home and the runtime.
    let parent = create_receiver_from_row::<R>(ctx, row)?;
    match cold_receiver(detached, receiver_binding(&parent), ctx.runtime_generation) {
        ReceiverVerdict::Qualified => Ok(Some(parent)),
        ReceiverVerdict::Absent => Ok(None),
        ReceiverVerdict::Contradicted => Err(invalid_detached_authority()),
    }
}

/// Observe the unreleased Home once it has a receipt and a runtime.
// formal: blocked — Borrow the stored Home, runtime and claims. | Sandbox aggregate and native pool claim | The observed binding is judged by create_rollback::cold_receiver_rules::cold_receiver. | cold_receiver::a_receiver_needs_the_exact_marker_and_authority
pub fn receiver_binding(parent: &Sandbox) -> Option<ReceiverBinding<'_>> {
    let home = parent
        .lifecycle
        .home
        .as_deref()
        .filter(|home| !home.released)?;
    let (receipt, runtime) = (home.receipt.as_ref()?, parent.runtime.as_ref()?);
    let origin = receipt.native_authority.as_deref();
    Some(ReceiverBinding {
        provision_generation: runtime.provision_generation,
        boot_is_valid: runtime.valid_boot_id(),
        home_is_valid: home.validate(&parent.id).is_ok(),
        origin: origin.map(|origin| receiver_claim(&origin.claim)),
        pool: home.native_pool.as_deref().map(|pool| ReceiverPool {
            cleaned: pool.cleaned,
            cleanup_recorded: pool.cleanup.is_some(),
            claim: pool.claim.as_ref().map(receiver_claim),
            request_matches: pool.claim.as_ref().map(|claim| &claim.request)
                == origin.map(|origin| &origin.claim.request),
        }),
    })
}

// formal: no decision — Borrow the names of one claim unchanged.
fn receiver_claim(claim: &NativePoolClaim) -> ReceiverClaim<'_> {
    ReceiverClaim {
        uid: &claim.uid,
        name: &claim.name,
        sandbox_name: claim.sandbox_name.as_deref(),
        runtime_generation: claim.request.runtime_generation,
    }
}

// formal: no decision — Build the existing error of a contradicting detached authority.
fn invalid_detached_authority() -> SandboxStoreError {
    SandboxStoreError::Corrupt(
        "detached Create receiver authority disagrees with its allocation".into(),
    )
}
