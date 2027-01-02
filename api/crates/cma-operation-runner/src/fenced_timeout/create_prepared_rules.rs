//! Exact forward observations for the admitted prepared Create.

use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::SandboxStatus,
};

use cma_sandbox_contract::native_authority::{same_claim_fields, ClaimField};
use cma_sandbox_contract::native_pool::NativePoolMember;

use super::{Confirmed, OperationResource, PhaseBError, ProviderObjectVersion, QuiescenceTarget};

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

/// Why the held lineage cannot be used with the reread Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreparedRereadError<E> {
    ChangedParent,
    HeldRead(E),
}

/// Rule — A changed parent requires retry before using the held read. An unchanged parent retains its exact result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_reread_result(expected, observed, held, result)))]
pub fn settle_prepared_reread<L, E>(
    expected: PreparedParentRuntime<'_>,
    observed: PreparedParentRuntime<'_>,
    held: Result<Option<L>, E>,
) -> Result<Option<L>, PreparedRereadError<E>> {
    if !prepared_parent_runtime_matches(expected, observed) {
        return Err(PreparedRereadError::ChangedParent);
    }
    match held {
        Ok(lineage) => Ok(lineage),
        Err(error) => Err(PreparedRereadError::HeldRead(error)),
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

/// The actions before a failed mint can reach the durable issuance ruling.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PreparedCredentialSettlement<T, Material, CredentialError, PhaseError> {
    Ready(T, Material),
    Refused(PhaseError),
    NeedsRuling(Result<T, PhaseError>, CredentialError),
}

/// Rule — Return the original sibling failure before any upstream mint failure, and adjudicate a credential failure only with custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_credential_settlement_result(inspected, material, result)))]
pub fn prepared_credential_settlement<T, M, C, D, W>(
    inspected: Result<T, super::PhaseBError<D, W>>,
    material: Result<Result<M, C>, super::PhaseBError<D, W>>,
) -> PreparedCredentialSettlement<T, M, C, super::PhaseBError<D, W>> {
    use PreparedCredentialSettlement::{NeedsRuling, Ready, Refused};

    match material {
        Ok(Ok(material)) => match inspected {
            Ok(value) => Ready(value, material),
            Err(error) => Refused(error),
        },
        Ok(Err(error)) => {
            if prepared_issuance_can_rule(&inspected) {
                NeedsRuling(inspected, error)
            } else {
                Refused(super::PhaseBError::CustodyLost)
            }
        }
        Err(failure) => match inspected {
            Ok(_) => Refused(failure),
            Err(error) => Refused(error),
        },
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

/// Rule — Use the original assignment only when the Home receipt names the same Claim and Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_member_assignment_result(claim, receipt, result)))]
pub fn prepared_member_assignment<'a>(
    claim: (&str, &str, Option<&'a str>),
    receipt: (&str, &str, Option<&str>),
) -> Option<&'a str> {
    let (name, uid, assigned) = claim;
    let (recorded_name, recorded_uid, recorded_assignment) = receipt;
    let (Some(assigned), Some(recorded_assignment)) = (assigned, recorded_assignment) else {
        return None;
    };
    if name == recorded_name && uid == recorded_uid && assigned == recorded_assignment {
        Some(assigned)
    } else {
        None
    }
}

/// The native part of a rollback request, with its separate recorded Claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedJournalClaim<'a> {
    pub request: &'a [ClaimField<'a>],
    /// The Adapter's complete Claim projection, including the recorded request and metadata.
    pub recorded: Option<&'a [ClaimField<'a>]>,
}

/// Exact original allocation, current writer and provider request in the rollback journal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedJournalRequest<'a> {
    pub sandbox: &'a str,
    pub allocation: &'a str,
    pub operation: &'a str,
    pub origin_fence: u64,
    pub generation: u64,
    pub holder: &'a str,
    pub owner_epoch: u64,
    pub write_fence: u64,
    pub action_key: &'a str,
    pub runtime: Option<&'a str>,
    pub native_claim: Option<PreparedJournalClaim<'a>>,
}

/// Rule — A rollback journal request must retain the original allocation, exact writer and full optional Claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_journal_request_result(expected, observed, result)))]
pub fn prepared_journal_request_matches(
    expected: PreparedJournalRequest<'_>,
    observed: PreparedJournalRequest<'_>,
) -> bool {
    expected.sandbox == observed.sandbox
        && expected.allocation == observed.allocation
        && expected.operation == observed.operation
        && expected.origin_fence == observed.origin_fence
        && expected.generation == observed.generation
        && expected.holder == observed.holder
        && expected.owner_epoch == observed.owner_epoch
        && expected.write_fence == observed.write_fence
        && expected.action_key == observed.action_key
        && match (expected.runtime, observed.runtime) {
            (None, None) => true,
            (Some(expected), Some(observed)) => expected == observed,
            _ => false,
        }
        && match (expected.native_claim, observed.native_claim) {
            (None, None) => true,
            (Some(expected), Some(observed)) => {
                same_claim_fields(expected.request, observed.request)
                    && match (expected.recorded, observed.recorded) {
                        (None, None) => true,
                        (Some(expected), Some(observed)) => same_claim_fields(expected, observed),
                        _ => false,
                    }
            }
            _ => false,
        }
}

/// The native cleanup authority and complete ordered member inventory.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedCleanupCheckpoint<'a> {
    pub authority: PreparedJournalClaim<'a>,
    pub members: &'a [NativePoolMember],
}

/// Rule — Confirm the same native cleanup checkpoint, including every ordered member and its optional PVC UID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_cleanup_checkpoint_result(proved, stored, result)))]
pub fn prepared_cleanup_checkpoint_matches(
    proved: PreparedCleanupCheckpoint<'_>,
    stored: Option<PreparedCleanupCheckpoint<'_>>,
) -> bool {
    let Some(checkpoint) = stored else {
        return false;
    };
    if !same_claim_fields(proved.authority.request, checkpoint.authority.request) {
        return false;
    }
    match (proved.authority.recorded, checkpoint.authority.recorded) {
        (None, None) => {}
        (Some(proved), Some(stored)) if same_claim_fields(proved, stored) => {}
        _ => return false,
    }

    let proved_members = proved.members;
    let stored_members = checkpoint.members;
    if proved_members.len() != stored_members.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= proved_members.len(),
            stored == Some(checkpoint),
            proved_members@ == proved.members@,
            stored_members@ == checkpoint.members@,
            proved_members.len() == stored_members.len(),
            forall|i: int| 0 <= i < index ==>
                prepared_checkpoint_member(#[trigger] proved_members@[i])
                    == prepared_checkpoint_member(stored_members@[i]),
        decreases proved_members.len() - index,
    ))]
    while index < proved_members.len() {
        let proved_member = &proved_members[index];
        let stored_member = &stored_members[index];
        let same_pvc = match (proved_member.pvc_uid.as_ref(), stored_member.pvc_uid.as_ref()) {
            (None, None) => true,
            (Some(proved), Some(stored)) => proved.as_str() == stored.as_str(),
            _ => false,
        };
        if proved_member.name.as_str() != stored_member.name.as_str()
            || proved_member.uid.as_str() != stored_member.uid.as_str()
            || !same_pvc
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!prepared_checkpoint_roster(proved_members@, stored_members@)) by {
                    if prepared_checkpoint_roster(proved_members@, stored_members@) {
                        assert(prepared_checkpoint_member(proved_members@[index as int])
                            == prepared_checkpoint_member(stored_members@[index as int]));
                        assert(false);
                    }
                };
            }
            return false;
        }
        index += 1;
    }
    true
}


/// Rule — A provider checkpoint confirms rollback only when it is exactly
/// the stored checkpoint and contains the admitted member's name and UID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_rollback_checkpoint_result(proved, stored, admitted, result)))]
pub fn prepared_rollback_checkpoint_matches(
    proved: PreparedCleanupCheckpoint<'_>,
    stored: Option<PreparedCleanupCheckpoint<'_>>,
    admitted: &NativePoolMember,
) -> bool {
    if !prepared_cleanup_checkpoint_matches(proved, stored) {
        return false;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= proved.members.len(),
            prepared_exact_checkpoint(proved, stored),
            forall|i: int| 0 <= i < index ==> !prepared_admitted_checkpoint_member(proved.members@, admitted, i),
        decreases proved.members.len() - index,
    ))]
    while index < proved.members.len() {
        let member = &proved.members[index];
        if member.name.as_str() == admitted.name.as_str()
            && member.uid.as_str() == admitted.uid.as_str()
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let i = index as int;
                if prepared_admitted_checkpoint_member(proved.members@, admitted, i) {
                    assert(exists|j: int| #[trigger] prepared_admitted_checkpoint_member(
                        proved.members@, admitted, j,
                    ));
                }
            }
            return true;
        }
        index += 1;
    }
    false
}

/// Rule — Prepared runtime inspection requires present status, completed
/// installation and no pending restore.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_inspection_ready_result(status, result)))]
pub fn prepared_inspection_ready(status: Option<(bool, bool)>) -> bool {
    matches!(status, Some((true, false)))
}

/// Rule — Only an applied or replayed Prepared publication wakes Agents.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_publication_wakes_result(confirmation, result)))]
pub fn prepared_publication_wakes(confirmation: Confirmed<()>) -> bool {
    matches!(confirmation, Confirmed::Applied(()) | Confirmed::Replayed(()))
}


/// Rule — Preserve the four existing Prepared Create retry delays. All
/// attempts from three onward use the maximum delay.
#[cfg_attr(verus_keep_ghost, verus_spec(delay => ensures prepared_retry_delay_result(attempt, delay)))]
pub fn prepared_retry_delay_ms(attempt: u32) -> u64 {
    match attempt {
        0 => 250,
        1 => 500,
        2 => 1_000,
        _ => 2_000,
    }
}

/// Rule — Keep the exact executing parent. An absent parent loses custody
/// and an unavailable read returns the existing retry delay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_parent_read_result(observed, delay, result)))]
pub fn prepared_parent_read<T, E, D, W>(
    observed: Result<Option<T>, E>,
    delay: D,
) -> Result<T, PhaseBError<D, W>> {
    match observed {
        Ok(Some(parent)) => Ok(parent),
        Ok(None) => Err(PhaseBError::CustodyLost),
        Err(_) => Err(PhaseBError::RetryAfter(delay)),
    }
}
