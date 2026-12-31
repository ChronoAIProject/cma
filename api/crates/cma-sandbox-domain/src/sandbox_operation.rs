//! Match a stored operation to the Sandbox state that can hold its work.

use crate::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
#[cfg(verus_keep_ghost)]
use crate::lease::lease_facts;
use crate::failed_provision_record::{failed_provision_preserved, SandboxFailedRuntimeProvision};
use crate::recovery_save_disposition::{
    recovery_attempt_preserved, recovery_save_disposition, RecoverySaveDisposition,
};
use crate::home_recovery_records::SandboxHomeRecovery;
use crate::rotation_records::SandboxRotationAgentIdentity;
use crate::runtime_binding::RuntimeBinding;
use crate::runtime_reservation::SandboxRuntimeProvisionReservation;
use crate::unpublished_recovery_records::{
    SandboxRecoveryConversationProof, SandboxUnpublishedRecoveryQuiescence,
};
use crate::SandboxModelError;
use cma_types::{seconds_from_rfc3339, AgentId, SandboxId, SandboxProfileId, SubjectId};
use crate::binding::validation::valid_sha256;
use crate::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_operation_spec.rs");

/// A settled operation may still be stored after the Sandbox stops owning it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_operation_owns_work(status, kind, result)))]
pub fn operation_owns_work(status: SandboxStatus, kind: MajorOpKind) -> bool {
    match status {
        SandboxStatus::Provisioning => {
            matches!(
                kind,
                MajorOpKind::ClaimPreparedSandbox | MajorOpKind::ProvisionSandbox
            )
        }
        SandboxStatus::Pausing => matches!(kind, MajorOpKind::PauseSandbox),
        SandboxStatus::Reviving => matches!(kind, MajorOpKind::ReviveSandbox),
        SandboxStatus::Rotating => matches!(kind, MajorOpKind::UpdateSandboxImage),
        SandboxStatus::Retiring => matches!(kind, MajorOpKind::RetireSandbox),
        SandboxStatus::Active
        | SandboxStatus::Paused
        | SandboxStatus::Failed
        | SandboxStatus::Retired => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_PROVIDER_PLAN_BYTES: usize = 64 * 1024;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_plan_object_rule(entries, result)))]
pub fn provider_plan_object(entries: Option<usize>) -> bool {
    matches!(entries, Some(count) if count != 0)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_plan_bytes_rule(bytes, result)))]
pub fn provider_plan_bytes(bytes: &[u8]) -> bool {
    bytes.len() <= MAX_PROVIDER_PLAN_BYTES
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_plan_inputs_rule(required, plan, expected, result)))]
pub fn provider_plan_inputs<'a, Plan>(
    required: bool,
    plan: &'a Plan,
    expected: &'a str,
) -> Option<(&'a Plan, &'a str)> {
    if required {
        Some((plan, expected))
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_plan_matches_rule(computed, stored, result)))]
pub fn provider_plan_matches(computed: &str, stored: &str) -> bool {
    computed == stored
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observed_recovery_rule(
    observed, reserved, boot, absent, conversations, source, high_water, receipt, result
)))]
pub fn observed_recovery_valid<Conversation, Receipt>(
    observed: Option<u64>,
    reserved: Option<&SandboxRuntimeProvisionReservation>,
    boot: Option<&String>,
    absent: bool,
    conversations: &[Conversation],
    source: u64,
    high_water: u64,
    receipt: Option<&Receipt>,
) -> bool {
    let Some(generation) = observed else {
        return true;
    };
    reserved.is_none()
        && boot.is_none()
        && absent
        && conversations.is_empty()
        && generation > source
        && generation <= high_water
        && (receipt.is_some() || generation == high_water)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reserved_recovery_rule(
    reservation, predecessor, operation, boot, absent, conversations, source, high_water, receipt, result
)))]
pub fn reserved_recovery_valid<Conversation, Receipt>(
    reservation: Option<&SandboxRuntimeProvisionReservation>,
    predecessor: Option<&ActiveOpLease>,
    operation: Option<&ActiveOpLease>,
    boot: Option<&String>,
    absent: bool,
    conversations: &[Conversation],
    source: u64,
    high_water: u64,
    receipt: Option<&Receipt>,
) -> bool {
    let Some(reservation) = reservation else {
        return predecessor.is_none();
    };
    let (Some(previous), Some(current)) = (predecessor, operation) else {
        return false;
    };
    let old = previous.observe();
    let next = current.observe();
    matches!(next.kind, MajorOpKind::UpdateSandboxImage)
        && boot.is_none()
        && absent
        && conversations.is_empty()
        && matches!(old.kind, MajorOpKind::ReviveSandbox)
        && matches!(old.phase, OpExecPhase::Executing)
        && old.id == reservation.operation_id.as_str()
        && old.id != next.id
        && old.origin != 0
        && old.fence.checked_add(1) == Some(next.origin)
        && reservation.generation > source
        && reservation.generation <= high_water
        && (receipt.is_some() || reservation.generation == high_water)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_receipt_preserved_rule(
    retained, candidate, result
)))]
pub fn recovery_receipt_preserved(
    retained: Option<&SandboxUnpublishedRecoveryQuiescence>,
    candidate: Option<&SandboxUnpublishedRecoveryQuiescence>,
) -> bool {
    let (previous, receipt) = match (retained, candidate) {
        (None, None) => return true,
        (Some(previous), Some(receipt)) => (previous, receipt),
        _ => return false,
    };
    if previous.operation_id.as_str() != receipt.operation_id.as_str()
        || previous.runtime_id.as_str() != receipt.runtime_id.as_str()
        || previous.runtime_generation != receipt.runtime_generation
        || previous.home_identity.as_str() != receipt.home_identity.as_str()
        || previous.provider_plan_sha256.as_str() != receipt.provider_plan_sha256.as_str()
        || previous.runtime_process_absent != receipt.runtime_process_absent
        || previous.completed_at.as_str() != receipt.completed_at.as_str()
        || previous.conversations.len() != receipt.conversations.len()
    {
        return false;
    }
    match (&previous.boot_id, &receipt.boot_id) {
        (None, None) => (),
        (Some(old), Some(new)) if old.as_str() == new.as_str() => (),
        _ => return false,
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant retained == Some(previous), candidate == Some(receipt),
            index <= receipt.conversations.len(), previous.conversations.len() == receipt.conversations.len(),
            forall|i: int| 0 <= i < index ==> conversation_matches(
                &previous.conversations[i], &receipt.conversations[i]
            ),
        decreases receipt.conversations.len() - index,
    ))]
    while index < receipt.conversations.len() {
        let old = &previous.conversations[index];
        let new = &receipt.conversations[index];
        if old.agent_id.0.as_str() != new.agent_id.0.as_str()
            || old.conversation_id.as_str() != new.conversation_id.as_str()
            || old.history_sha256.as_str() != new.history_sha256.as_str()
        {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(!conversation_matches(
                    &previous.conversations[index as int], &receipt.conversations[index as int]
                ));
                assert(!identical_quiescence(previous, receipt));
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RecoveryRecord<'a, Plan> {
    pub operation: &'a str,
    pub admitted: &'a str,
    pub sandbox: &'a SandboxId,
    pub owner: &'a SubjectId,
    pub profile: &'a SandboxProfileId,
    pub revision: u32,
    pub digest: &'a str,
    pub agents: &'a [SandboxRotationAgentIdentity],
    pub predecessor: Option<&'a ActiveOpLease>,
    pub proved_sandbox: &'a SandboxId,
    pub runtime: &'a str,
    pub generation: u64,
    pub reservation: Option<&'a SandboxRuntimeProvisionReservation>,
    pub observed: Option<u64>,
    pub home: &'a str,
    pub boot: Option<&'a str>,
    pub absent: bool,
    pub requires_quiescence: bool,
    pub plan: &'a Plan,
    pub plan_digest: &'a str,
    pub conversations: &'a [SandboxRecoveryConversationProof],
    pub receipt: Option<&'a SandboxUnpublishedRecoveryQuiescence>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_record_fields_rule(
    before, after, result
)))]
pub fn recovery_record_fields<Plan>(before: &RecoveryRecord<'_, Plan>, after: &RecoveryRecord<'_, Plan>) -> bool {
    if before.operation != after.operation || before.admitted != after.admitted
        || before.sandbox.as_str() != after.sandbox.as_str()
        || before.owner.as_str() != after.owner.as_str()
        || before.profile.as_str() != after.profile.as_str()
        || before.revision != after.revision || before.digest != after.digest
        || before.agents.len() != after.agents.len()
        || before.proved_sandbox.as_str() != after.proved_sandbox.as_str()
        || before.runtime != after.runtime || before.generation != after.generation
        || before.observed != after.observed || before.home != after.home
        || before.absent != after.absent || before.requires_quiescence != after.requires_quiescence
        || before.plan_digest != after.plan_digest || before.conversations.len() != after.conversations.len()
    {
        return false;
    }
    match (before.predecessor, after.predecessor) {
        (None, None) => (),
        (Some(left), Some(right)) if left.same_retained_custody(right) => (),
        _ => return false,
    }
    match (before.reservation, after.reservation) {
        (None, None) => (),
        (Some(left), Some(right)) if left.generation == right.generation
            && left.operation_id.as_str() == right.operation_id.as_str() => (),
        _ => return false,
    }
    match (before.boot, after.boot) {
        (None, None) => (),
        (Some(left), Some(right)) if left == right => (),
        _ => return false,
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= before.agents.len(), before.agents.len() == after.agents.len(),
            forall|i: int| 0 <= i < index ==> recovery_agent_equal(&before.agents[i], &after.agents[i]),
        decreases before.agents.len() - index,
    ))]
    while index < before.agents.len() {
        let left = &before.agents[index];
        let right = &after.agents[index];
        if left.agent_id.as_str() != right.agent_id.as_str()
            || left.workspace_id.as_str() != right.workspace_id.as_str()
            || left.worktree_id.as_str() != right.worktree_id.as_str()
            || left.conversation_id.as_str() != right.conversation_id.as_str()
        {
            return false;
        }
        index += 1;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= before.conversations.len(), before.conversations.len() == after.conversations.len(),
            before.agents.len() == after.agents.len(),
            forall|i: int| 0 <= i < before.agents.len() ==> recovery_agent_equal(&before.agents[i], &after.agents[i]),
            forall|i: int| 0 <= i < index ==> conversation_matches(&before.conversations[i], &after.conversations[i]),
        decreases before.conversations.len() - index,
    ))]
    while index < before.conversations.len() {
        let left = &before.conversations[index];
        let right = &after.conversations[index];
        if left.agent_id.as_str() != right.agent_id.as_str()
            || left.conversation_id.as_str() != right.conversation_id.as_str()
            || left.history_sha256.as_str() != right.history_sha256.as_str()
        {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires plan_equal.requires((before.plan, after.plan)),
        recovery_plan_unique(plan_equal, before.plan, after.plan),
    ensures recovery_record_retained_rule(before, after, plan_equal, result)
))]
pub fn recovery_record_retained<'a, Plan>(
    before: &RecoveryRecord<'a, Plan>,
    after: &RecoveryRecord<'a, Plan>,
    plan_equal: impl FnOnce(&'a Plan, &'a Plan) -> bool,
) -> bool {
    recovery_record_fields(before, after)
        && plan_equal(before.plan, after.plan)
        && (before.receipt.is_none() || recovery_receipt_preserved(before.receipt, after.receipt))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires before is Some && after is Some ==> plan_equal.requires((before->Some_0.plan, after->Some_0.plan))
        && recovery_plan_unique(plan_equal, before->Some_0.plan, after->Some_0.plan),
    ensures recovery_save_rule(status, before, after, prior_failure, next_failure, attempted, next_attempted, plan_equal, result)
))]
pub fn recovery_save<'a, Plan>(
    status: SandboxStatus,
    before: Option<&RecoveryRecord<'a, Plan>>,
    after: Option<&RecoveryRecord<'a, Plan>>,
    prior_failure: Option<&SandboxFailedRuntimeProvision>,
    next_failure: Option<&SandboxFailedRuntimeProvision>,
    attempted: bool,
    next_attempted: bool,
    plan_equal: impl FnOnce(&'a Plan, &'a Plan) -> bool,
) -> Result<(), SandboxModelError> {
    if matches!(recovery_save_disposition(status, after.is_some()), RecoverySaveDisposition::Retiring) {
        return Ok(());
    }
    let preserved = match (before, after) {
        (None, None) => true,
        (Some(left), Some(right)) => recovery_record_retained(left, right, plan_equal)
            && recovery_receipt_preserved(left.receipt, right.receipt),
        _ => false,
    };
    if preserved && failed_provision_preserved(prior_failure, next_failure)
        && recovery_attempt_preserved(attempted, next_attempted)
    {
        Ok(())
    } else {
        Err(SandboxModelError::InvalidValue { field: "sandbox.unpublished_runtime_recovery.quiescence" })
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_receipt_header_rule(
    receipt, operation, runtime, generation, home, boot, digest, result
)))]
pub fn recovery_receipt_header(
    receipt: &SandboxUnpublishedRecoveryQuiescence,
    operation: &str,
    runtime: &str,
    generation: u64,
    home: &str,
    boot: Option<&str>,
    digest: &str,
) -> bool {
    receipt.operation_id.as_str() == operation
        && receipt.runtime_id.as_str() == runtime
        && receipt.runtime_generation == generation
        && receipt.home_identity.as_str() == home
        && match (&receipt.boot_id, boot) {
            (None, None) => true,
            (Some(held), Some(proved)) => held.as_str() == proved,
            _ => false,
        }
        && receipt.provider_plan_sha256.as_str() == digest
        && receipt.runtime_process_absent
        && seconds_from_rfc3339(&receipt.completed_at).is_some()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_conversation_index_rule(
    conversations@, agent, conversation, result
)))]
pub fn recovery_conversation_index(
    conversations: &[SandboxRecoveryConversationProof],
    agent: &AgentId,
    conversation: &str,
) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= conversations.len(),
            forall|i: int| 0 <= i < index ==> !recovery_pair(&conversations[i], agent, conversation),
        decreases conversations.len() - index,
    ))]
    while index < conversations.len() {
        let row = &conversations[index];
        if row.agent_id.as_str() == agent.as_str() && row.conversation_id.as_str() == conversation {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_unique_pairs_rule(conversations@, result)))]
pub fn recovery_unique_pairs(conversations: &[SandboxRecoveryConversationProof]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= conversations.len(),
            forall|i: int| 0 <= i < index ==> recovery_first_pair(conversations@, i),
        decreases conversations.len() - index,
    ))]
    while index < conversations.len() {
        let row = &conversations[index];
        let conversation = row.conversation_id.as_str();
        let first = recovery_conversation_index(conversations, &row.agent_id, conversation);
        if first != Some(index) {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(recovery_pair(&conversations[index as int], &row.agent_id, conversation));
                assert(first is Some);
                assert(first->Some_0 < index);
                assert(!recovery_first_pair(conversations@, index as int));
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_pairs_covered_rule(
    expected@, actual@, result
)))]
pub fn recovery_pairs_covered(
    expected: &[SandboxRecoveryConversationProof],
    actual: &[SandboxRecoveryConversationProof],
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= expected.len(),
            forall|i: int| 0 <= i < index ==> recovery_proof_covered(actual@, &expected[i]),
        decreases expected.len() - index,
    ))]
    while index < expected.len() {
        let row = &expected[index];
        if recovery_conversation_index(actual, &row.agent_id, &row.conversation_id).is_none() {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_receipt_members_rule(
    expected@, actual@, result
)))]
pub fn recovery_receipt_members(
    expected: &[SandboxRecoveryConversationProof],
    actual: &[SandboxRecoveryConversationProof],
) -> bool {
    if !recovery_unique_pairs(actual)
        || !recovery_pairs_covered(expected, actual)
        || !recovery_pairs_covered(actual, expected)
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= actual.len(), recovery_unique_pairs_rule(actual@, true),
            recovery_pairs_covered_rule(expected@, actual@, true),
            recovery_pairs_covered_rule(actual@, expected@, true),
            forall|i: int| 0 <= i < index ==> recovery_history_valid(&actual[i]),
        decreases actual.len() - index,
    ))]
    while index < actual.len() {
        if !valid_sha256(&actual[index].history_sha256) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_binding_matches_rule(
    suspended, runtime_id, generation, boot, result
)))]
pub fn recovery_binding_matches(
    suspended: Option<&RuntimeBinding>,
    runtime_id: &str,
    generation: u64,
    boot: Option<&str>,
) -> bool {
    let Some(binding) = suspended else {
        return true;
    };
    binding.runtime_id.as_str() == runtime_id
        && binding.provision_generation == Some(generation)
        && match (boot, &binding.boot_id) {
            (Some(proved), Some(held)) => held.as_str() == proved,
            _ => true,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_quiescence_state_rule(
    admitted, receipt, runtime, suspended, reservation, high_water, generation, boot, result
)))]
pub fn recovery_quiescence_state(
    admitted: u64,
    receipt: Option<&SandboxUnpublishedRecoveryQuiescence>,
    runtime: Option<&RuntimeBinding>,
    suspended: Option<&RuntimeBinding>,
    reservation: Option<&SandboxRuntimeProvisionReservation>,
    high_water: u64,
    generation: u64,
    boot: Option<&str>,
) -> bool {
    match receipt {
        Some(receipt) => match seconds_from_rfc3339(&receipt.completed_at) {
            Some(at) => at >= admitted,
            None => false,
        },
        None => runtime.is_none() && suspended.is_some() && reservation.is_none()
            && (high_water == generation || (boot.is_none() && high_water > generation)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_update_operation_rule(operation, result)))]
pub fn recovery_update_operation(operation: Option<&ActiveOpLease>) -> Option<&ActiveOpLease> {
    let lease = operation?;
    if matches!(lease.observe().kind, MajorOpKind::UpdateSandboxImage) {
        Some(lease)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_identity_home_rule(
    sandbox, owner, profile, revision, digest, home, retained_sandbox, retained_owner,
    retained_profile, retained_revision, retained_digest, result
)))]
pub fn recovery_identity_home<'a>(
    sandbox: &SandboxId,
    owner: &SubjectId,
    profile: &SandboxProfileId,
    revision: u32,
    digest: &str,
    home: Option<&'a SandboxHomeRecovery>,
    retained_sandbox: &SandboxId,
    retained_owner: &SubjectId,
    retained_profile: &SandboxProfileId,
    retained_revision: u32,
    retained_digest: &str,
) -> Option<&'a SandboxHomeRecovery> {
    if sandbox.as_str() != retained_sandbox.as_str()
        || owner.as_str() != retained_owner.as_str()
        || profile.as_str() != retained_profile.as_str()
        || revision != retained_revision
        || digest != retained_digest
    {
        return None;
    }
    home
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_source_header_rule(
    operation, retained_operation, sandbox, proved_sandbox, home, generation, identity, boot,
    absent, conversations, result
)))]
pub fn recovery_source_header(
    operation: &ActiveOpLease,
    retained_operation: &str,
    sandbox: &SandboxId,
    proved_sandbox: &SandboxId,
    home: &SandboxHomeRecovery,
    generation: u64,
    identity: &str,
    boot: Option<&str>,
    absent: bool,
    conversations: &[SandboxRecoveryConversationProof],
) -> bool {
    operation.observe().id == retained_operation
        && sandbox.as_str() == proved_sandbox.as_str()
        && home.source_generation == generation
        && home.home_identity.as_str() == identity
        && (boot.is_some() || (absent && conversations.is_empty()))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_agent_members_rule(
    conversations@, agents@, result
)))]
pub fn recovery_agent_members(
    conversations: &[SandboxRecoveryConversationProof],
    agents: &[SandboxRotationAgentIdentity],
) -> bool {
    if conversations.len() != agents.len() || !recovery_unique_pairs(conversations) {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= agents.len(), conversations.len() == agents.len(),
            recovery_unique_pairs_rule(conversations@, true),
            forall|i: int| 0 <= i < index ==> recovery_agent_covered(conversations@, &agents[i]),
        decreases agents.len() - index,
    ))]
    while index < agents.len() {
        let agent = &agents[index];
        if recovery_conversation_index(conversations, &agent.agent_id, &agent.conversation_id).is_none() {
            return false;
        }
        index += 1;
    }
    true
}
