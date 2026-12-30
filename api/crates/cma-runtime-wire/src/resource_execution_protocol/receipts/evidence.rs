use super::{
    BarrierRequestV1, ExecutionBasisV1, GrantFamilyKey, IndependentAuthorityV1, MemberKey,
    ProtectedCapability, ReleaseKey, StopReason,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("evidence_spec.rs");

// Rule — Match complete release identity, including the receiver boot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == same_release_rule(left, right)))]
pub fn same_release(left: &ReleaseKey, right: &ReleaseKey) -> bool {
    left.response_id.as_str() == right.response_id.as_str()
        && left.content_fingerprint.as_str() == right.content_fingerprint.as_str()
        && left.receiver.same_receiver(&right.receiver)
}

// Rule — Match the member variant and the complete identity carried by it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == same_member_rule(left, right)))]
pub fn same_member(left: &MemberKey, right: &MemberKey) -> bool {
    match (left, right) {
        (MemberKey::Release { release: left }, MemberKey::Release { release: right }) => {
            same_release(left, right)
        }
        (MemberKey::Execution { execution: left }, MemberKey::Execution { execution: right }) => {
            left.command_id.as_str() == right.command_id.as_str()
                && left.command_fingerprint.as_str() == right.command_fingerprint.as_str()
                && left.dispatch_sequence.get() == right.dispatch_sequence.get()
                && left.prompt_id.as_str() == right.prompt_id.as_str()
                && left.turn_id.as_str() == right.turn_id.as_str()
                && left.agent_id.as_str() == right.agent_id.as_str()
                && left.receiver.same_receiver(&right.receiver)
                && left.attempt.get() == right.attempt.get()
        }
        _ => false,
    }
}

// Rule — Match the complete grant family identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == same_family_rule(left, right)))]
pub fn same_family(left: &GrantFamilyKey, right: &GrantFamilyKey) -> bool {
    left.origin.as_str() == right.origin.as_str()
        && left.share_id.as_str() == right.share_id.as_str()
        && left.generation.get() == right.generation.get()
}

// Rule — Match the full barrier request, including revocation and the registered member.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == same_barrier_request_rule(left, right)))]
pub fn same_barrier_request(left: &BarrierRequestV1, right: &BarrierRequestV1) -> bool {
    use StopReason::*;
    left.protocol == right.protocol
        && left.revocation.operation_id.as_str() == right.revocation.operation_id.as_str()
        && same_family(&left.revocation.family, &right.revocation.family)
        && left.revocation.watermark.get() == right.revocation.watermark.get()
        && same_member(&left.member, &right.member)
        && left.registration.as_str() == right.registration.as_str()
        && matches!(
            (left.reason, right.reason),
            (ShareRevoked, ShareRevoked)
                | (CapabilityNarrowed, CapabilityNarrowed)
                | (ContinuationExpired, ContinuationExpired)
                | (Recovery, Recovery)
        )
}

// Rule — Match the exact capability tag.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == same_capability_rule(left, right)))]
pub fn same_capability(left: ProtectedCapability, right: ProtectedCapability) -> bool {
    use ProtectedCapability::*;
    matches!(
        (left, right),
        (ReadDetails, ReadDetails)
            | (ReadHistory, ReadHistory)
            | (ReadArtifacts, ReadArtifacts)
            | (ReadFiles, ReadFiles)
            | (Prompt, Prompt)
            | (ResolveApproval, ResolveApproval)
            | (OperateAgent, OperateAgent)
    )
}

// Rule — Match both independent authority variant and its complete provenance.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == same_independent_authority_rule(left, right)))]
pub fn same_independent_authority(
    left: &IndependentAuthorityV1,
    right: &IndependentAuthorityV1,
) -> bool {
    use IndependentAuthorityV1::*;
    match (left, right) {
        (GlobalOperator, GlobalOperator) => true,
        (
            OwningOrganization {
                issuer,
                organization,
                role,
            },
            OwningOrganization {
                issuer: other_issuer,
                organization: other_organization,
                role: other_role,
            },
        ) => {
            issuer.as_str() == other_issuer.as_str()
                && organization.as_str() == other_organization.as_str()
                && role.as_str() == other_role.as_str()
        }
        (
            ExternalBinding {
                binding,
                generation,
            },
            ExternalBinding {
                binding: other,
                generation: other_generation,
            },
        ) => binding.as_str() == other.as_str() && generation.get() == other_generation.get(),
        _ => false,
    }
}

// Rule — Match the entire authorization basis without equating different variants.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == same_execution_basis_rule(left, right)))]
pub fn same_execution_basis(left: &ExecutionBasisV1, right: &ExecutionBasisV1) -> bool {
    use ExecutionBasisV1::*;
    match (left, right) {
        (Share { grant: left }, Share { grant: right }) => {
            same_family(&left.family, &right.family)
                && left.share_revision.get() == right.share_revision.get()
                && left.policy_revision.get() == right.policy_revision.get()
                && left.target_ancestry.as_str() == right.target_ancestry.as_str()
                && left.actor.as_str() == right.actor.as_str()
                && same_capability(left.capability, right.capability)
        }
        (
            IndependentOwner {
                owner,
                actor,
                target_ancestry,
                capability,
            },
            IndependentOwner {
                owner: right_owner,
                actor: right_actor,
                target_ancestry: right_target,
                capability: right_capability,
            },
        ) => {
            owner.as_str() == right_owner.as_str()
                && actor.as_str() == right_actor.as_str()
                && target_ancestry.as_str() == right_target.as_str()
                && same_capability(*capability, *right_capability)
        }
        (
            Independent {
                authority,
                owner,
                actor,
                target_ancestry,
                capability,
            },
            Independent {
                authority: right_authority,
                owner: right_owner,
                actor: right_actor,
                target_ancestry: right_target,
                capability: right_capability,
            },
        ) => {
            same_independent_authority(authority, right_authority)
                && owner.as_str() == right_owner.as_str()
                && actor.as_str() == right_actor.as_str()
                && target_ancestry.as_str() == right_target.as_str()
                && same_capability(*capability, *right_capability)
        }
        _ => false,
    }
}
