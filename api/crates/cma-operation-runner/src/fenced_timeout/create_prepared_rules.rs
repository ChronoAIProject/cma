//! Exact forward observations for the admitted prepared Create.

use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::SandboxStatus,
};

use super::{OperationResource, ProviderObjectVersion, QuiescenceTarget};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("create_prepared_rules_spec.rs");

/// Rule — A prepared Create starts reads only for its executing numbered operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_create_executes_result(kind, phase, result)))]
pub fn prepared_create_executes(kind: MajorOpKind, phase: OpExecPhase) -> bool {
    matches!(kind, MajorOpKind::ClaimPreparedSandbox) && matches!(phase, OpExecPhase::Executing)
}

/// The initial ownership read found no prepared lineage.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct MissingPreparedLineage;

/// Rule — Only the exact lineage from the first ownership read permits preparation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_lineage_result(lineage, result)))]
pub fn require_prepared_lineage<T>(lineage: Option<T>) -> Result<T, MissingPreparedLineage> {
    match lineage {
        Some(lineage) => Ok(lineage),
        None => Err(MissingPreparedLineage),
    }
}

/// The fields compared by the durable parent runtime binding.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedBinding<'a> {
    pub handle: &'a str,
    pub image: &'a str,
    pub boot: Option<&'a str>,
    pub generation: Option<u64>,
    pub bound_at: &'a str,
}

/// One parent snapshot used by the original and final executing reads.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedParentRuntime<'a> {
    pub revision: u64,
    pub runtime: Option<PreparedBinding<'a>>,
}

/// Rule — The reread must retain the revision and every component of its optional runtime binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_parent_runtime_matches_result(expected, observed, result)))]
pub fn prepared_parent_runtime_matches(
    expected: PreparedParentRuntime<'_>,
    observed: PreparedParentRuntime<'_>,
) -> bool {
    expected.revision == observed.revision
        && match (expected.runtime, observed.runtime) {
            (None, None) => true,
            (Some(expected), Some(observed)) => {
                expected.handle == observed.handle
                    && expected.image == observed.image
                    && match (expected.boot, observed.boot) {
                        (None, None) => true,
                        (Some(expected), Some(observed)) => expected == observed,
                        _ => false,
                    }
                    && expected.generation == observed.generation
                    && expected.bound_at == observed.bound_at
            }
            _ => false,
        }
}

/// Agent resource identity fixed by the request or returned by the provider.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedResources<'a> {
    pub fence: u64,
    pub operation: &'a str,
    pub agent: &'a str,
    pub conversation: &'a str,
    pub commit: &'a str,
    pub worktree: &'a str,
    pub branch: &'a str,
    pub home: &'a str,
}

/// Rule — Accept only the requested Agent resources and their nonzero output stream.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_resources_match_result(expected, observed, output_stream, result)))]
pub fn prepared_resources_match(
    expected: PreparedResources<'_>,
    observed: PreparedResources<'_>,
    output_stream: u128,
) -> bool {
    expected.fence == observed.fence
        && expected.operation == observed.operation
        && expected.agent == observed.agent
        && expected.conversation == observed.conversation
        && expected.commit == observed.commit
        && expected.worktree == observed.worktree
        && expected.branch == observed.branch
        && expected.home == observed.home
        && output_stream != 0
}

/// Evidence for the original allocation and runtime read under rollback custody.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedRollbackBinding<'a> {
    pub parent: &'a str,
    pub allocation: &'a str,
    pub claim_uid: &'a str,
    pub claim_version: &'a str,
    pub claim_generation: u64,
    pub runtime_generation: Option<u64>,
    pub boot: Option<&'a str>,
}

/// The admitted allocation target from the numbered operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedRollbackTarget<'a> {
    pub kind: MajorOpKind,
    pub sandbox: &'a str,
    pub allocation: &'a str,
    pub claim_uid: &'a str,
    pub claim_version: &'a str,
    pub generation: u64,
}

/// Rule — Rollback addresses only the original Claim and its recorded bound runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_rollback_matches_result(target, observed, result)))]
pub fn prepared_rollback_matches(
    target: PreparedRollbackTarget<'_>,
    observed: PreparedRollbackBinding<'_>,
) -> bool {
    matches!(target.kind, MajorOpKind::ClaimPreparedSandbox)
        && target.sandbox == observed.parent
        && target.allocation == observed.allocation
        && target.claim_uid == observed.claim_uid
        && target.claim_version == observed.claim_version
        && target.generation == observed.claim_generation
        && observed.runtime_generation == Some(target.generation)
        && observed.boot.is_some()
}

/// The readiness fields of the single Workspace and Agent in a preparation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedWorkspace<'a> {
    pub commit: Option<&'a str>,
    pub setup_ready: bool,
    pub skills_present: bool,
    pub conversation: Option<&'a str>,
}

/// Rule — The prepared Workspace must be ready and its admitted runtime must retain
/// the original handle, image and boot at the admitted generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_runtime_matches_result(workspace, admitted_generation, expected, observed, result)))]
pub fn prepared_runtime_matches(
    workspace: PreparedWorkspace<'_>,
    admitted_generation: u64,
    expected: PreparedBinding<'_>,
    observed: PreparedBinding<'_>,
) -> bool {
    workspace.commit.is_some()
        && workspace.setup_ready
        && workspace.skills_present
        && workspace.conversation.is_some()
        && expected.generation == Some(admitted_generation)
        && observed.generation == Some(admitted_generation)
        && expected.handle == observed.handle
        && expected.image == observed.image
        && match (expected.boot, observed.boot) {
            (None, None) => true,
            (Some(expected), Some(observed)) => expected == observed,
            _ => false,
        }
}

/// The admitted prepared request and owned preparation read before dispatch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedAdoption<'a> {
    pub resource: &'a OperationResource,
    pub kind: MajorOpKind,
    pub phase: OpExecPhase,
    pub status: SandboxStatus,
    pub reservation_claimed: bool,
    pub sandbox: &'a str,
    pub target: &'a str,
    pub reservation: &'a str,
    pub installed: Option<&'a str>,
    pub admitted_installation: Option<&'a str>,
    pub credential_generation: Option<u64>,
}

/// Rule — A claimed reservation must refer to the executing provisioning parent and
/// carry its admitted installation and generation-one credential.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_adoption_matches_result(facts, result)))]
pub fn prepared_adoption_matches(facts: PreparedAdoption<'_>) -> bool {
    matches!(facts.resource, OperationResource::Sandbox)
        && matches!(facts.kind, MajorOpKind::ClaimPreparedSandbox)
        && matches!(facts.phase, OpExecPhase::Executing)
        && matches!(facts.status, SandboxStatus::Provisioning)
        && facts.reservation_claimed
        && facts.sandbox == facts.target
        && facts.sandbox == facts.reservation
        && facts.credential_generation == Some(1)
        && match (facts.installed, facts.admitted_installation) {
            (Some(installed), Some(admitted)) => installed == admitted,
            _ => false,
        }
}

/// Rule — Only a lost inspection claim suppresses settlement of a failed mint.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_issuance_can_rule_result(inspected, result)))]
pub fn prepared_issuance_can_rule<T, D, W>(
    inspected: &Result<T, super::PhaseBError<D, W>>,
) -> bool {
    !matches!(inspected, Err(super::PhaseBError::CustodyLost))
}

/// Rule — A fatal issuance ruling wins. Otherwise preserve the observed
/// inspection failure when there is one and use the issuance ruling on success.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_issuance_disposition_result(inspected, ruling, result)))]
pub fn prepared_issuance_disposition<T, D, W>(
    inspected: Result<T, super::PhaseBError<D, W>>,
    ruling: super::PhaseBError<D, W>,
) -> super::PhaseBError<D, W> {
    match (inspected, ruling) {
        (_, super::PhaseBError::Fatal) => super::PhaseBError::Fatal,
        (Err(failure), _) => failure,
        (_, ruling) => ruling,
    }
}

/// Rule — Select the first checkpoint member with the admitted name and UID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_member_index_result(target, members, result)))]
pub fn prepared_member_index(target: (&str, &str), members: &[(&str, &str)]) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= members@.len(),
            forall|i: int| 0 <= i < index ==> !prepared_member_at(target, members@, i),
        decreases members@.len() - index,
    ))]
    while index < members.len() {
        let member = members[index];
        if member.0 == target.0 && member.1 == target.1 {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// Rule — A prepared rollback addresses the allocation's original assigned Claim without a controller override.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_rollback_pin_result(target, result)))]
pub fn prepared_rollback_pin(target: &QuiescenceTarget) -> Option<(&str, &ProviderObjectVersion)> {
    match target {
        QuiescenceTarget::Allocation {
            allocation_id,
            claim: Some(claim),
            controller: None,
        } => Some((allocation_id.as_str(), claim)),
        _ => None,
    }
}

/// Rule — A prepared hierarchy step keeps the recorded child only when it is the sole entry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_only_child_result(children, result)))]
pub fn prepared_only_child<T>(children: &[T]) -> Option<&T> {
    if children.len() == 1 {
        Some(&children[0])
    } else {
        None
    }
}
