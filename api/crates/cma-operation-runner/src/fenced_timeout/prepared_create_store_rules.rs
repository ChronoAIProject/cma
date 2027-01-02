//! Qualify the Prepared Create receipt before opening publication.

use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_create_store_rules_spec.rs");

/// The claimed preparation and Sandbox must still name the same runtime process.
#[cfg_attr(verus_keep_ghost, verus_spec(equal =>
    ensures prepared_owned_runtime_result(reserved, sandbox, equal),
))]
pub fn prepared_owned_runtime_matches(
    reserved: Option<&RuntimeBinding>,
    sandbox: Option<&RuntimeBinding>,
) -> bool {
    let (Some(reserved), Some(sandbox)) = (reserved, sandbox) else {
        return false;
    };
    reserved.same_environment(sandbox)
        && match (&reserved.boot_id, &sandbox.boot_id) {
            (None, None) => true,
            (Some(left), Some(right)) => left.as_str() == right.as_str(),
            _ => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreparedCheckpointObservation<P> {
    Phase(OpExecPhase),
    Kind(MajorOpKind),
    Prior(Option<P>),
    WriteMatched(u64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PreparedCheckpointStep<P> {
    Conflict,
    BuildPhaseSelector,
    Prepared,
    DetachedOnly,
    RequireAbsent,
    RequireOriginal(P),
    Applied,
    Superseded,
}

/// Constrain a cleanup checkpoint to the original prior evidence and live
/// rollback custody. Cold Create uses this checkpoint only for a detached Home.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures prepared_checkpoint_cas_result(observed, step),
))]
pub fn prepared_checkpoint_cas<P>(
    observed: PreparedCheckpointObservation<P>,
) -> PreparedCheckpointStep<P> {
    match observed {
        PreparedCheckpointObservation::Phase(OpExecPhase::FencingRollback) => {
            PreparedCheckpointStep::BuildPhaseSelector
        }
        PreparedCheckpointObservation::Kind(MajorOpKind::ClaimPreparedSandbox) => {
            PreparedCheckpointStep::Prepared
        }
        PreparedCheckpointObservation::Kind(MajorOpKind::ProvisionSandbox) => {
            PreparedCheckpointStep::DetachedOnly
        }
        PreparedCheckpointObservation::Prior(None) => PreparedCheckpointStep::RequireAbsent,
        PreparedCheckpointObservation::Prior(Some(prior)) => {
            PreparedCheckpointStep::RequireOriginal(prior)
        }
        PreparedCheckpointObservation::WriteMatched(1) => PreparedCheckpointStep::Applied,
        PreparedCheckpointObservation::WriteMatched(_) => PreparedCheckpointStep::Superseded,
        _ => PreparedCheckpointStep::Conflict,
    }
}

/// The returned receipt must name the original operation key and current fence.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures prepared_publication_receipt_result(kind, current_fence, original_key, reply_fence, reply_key, accepted),
))]
pub fn prepared_publication_receipt_matches(
    kind: MajorOpKind,
    current_fence: u64,
    original_key: &str,
    reply_fence: u64,
    reply_key: &str,
) -> bool {
    matches!(kind, MajorOpKind::ClaimPreparedSandbox)
        && reply_fence == current_fence
        && reply_key == original_key
}

/// Read the held preparation and its cleanup checkpoint only in rollback.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures prepared_rollback_read_result(kind, phase, allowed),
))]
pub fn prepared_rollback_read_allowed(kind: MajorOpKind, phase: OpExecPhase) -> bool {
    matches!(
        (kind, phase),
        (
            MajorOpKind::ClaimPreparedSandbox,
            OpExecPhase::FencingRollback
        )
    )
}
