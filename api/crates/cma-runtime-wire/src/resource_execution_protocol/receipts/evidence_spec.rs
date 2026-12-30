use cma_resource_execution_protocol::{digest_text, opaque_id_text, number};
use super::super::identity::receiver_keys_match;

verus! {
pub open spec fn same_release_rule(left: &ReleaseKey, right: &ReleaseKey) -> bool {
    &&& opaque_id_text(&left.response_id) == opaque_id_text(&right.response_id)
    &&& digest_text(&left.content_fingerprint) == digest_text(&right.content_fingerprint)
    &&& receiver_keys_match(&left.receiver, &right.receiver)
}

pub open spec fn same_member_rule(left: &MemberKey, right: &MemberKey) -> bool {
    match (left, right) {
        (MemberKey::Release { release: l }, MemberKey::Release { release: r }) => same_release_rule(l, r),
        (MemberKey::Execution { execution: l }, MemberKey::Execution { execution: r }) => {
            &&& opaque_id_text(&l.command_id) == opaque_id_text(&r.command_id)
            &&& digest_text(&l.command_fingerprint) == digest_text(&r.command_fingerprint)
            &&& number(l.dispatch_sequence) == number(r.dispatch_sequence)
            &&& opaque_id_text(&l.prompt_id) == opaque_id_text(&r.prompt_id)
            &&& opaque_id_text(&l.turn_id) == opaque_id_text(&r.turn_id)
            &&& opaque_id_text(&l.agent_id) == opaque_id_text(&r.agent_id)
            &&& receiver_keys_match(&l.receiver, &r.receiver)
            &&& number(l.attempt) == number(r.attempt)
        }
        _ => false,
    }
}

pub open spec fn same_family_rule(left: &GrantFamilyKey, right: &GrantFamilyKey) -> bool {
    digest_text(&left.origin) == digest_text(&right.origin)
        && opaque_id_text(&left.share_id) == opaque_id_text(&right.share_id)
        && number(left.generation) == number(right.generation)
}

pub open spec fn same_barrier_request_rule(left: &BarrierRequestV1, right: &BarrierRequestV1) -> bool {
    &&& left.protocol == right.protocol
    &&& left.reason == right.reason
    &&& digest_text(&left.registration) == digest_text(&right.registration)
    &&& digest_text(&left.revocation.operation_id) == digest_text(&right.revocation.operation_id)
    &&& number(left.revocation.watermark) == number(right.revocation.watermark)
    &&& same_family_rule(&left.revocation.family, &right.revocation.family)
    &&& same_member_rule(&left.member, &right.member)
}

pub open spec fn same_capability_rule(left: ProtectedCapability, right: ProtectedCapability) -> bool {
    left == right
}

pub open spec fn same_independent_authority_rule(left: &IndependentAuthorityV1, right: &IndependentAuthorityV1) -> bool {
    match (left, right) {
        (IndependentAuthorityV1::GlobalOperator, IndependentAuthorityV1::GlobalOperator) => true,
        (IndependentAuthorityV1::OwningOrganization { issuer: a, organization: b, role: c },
         IndependentAuthorityV1::OwningOrganization { issuer: x, organization: y, role: z }) =>
            digest_text(a) == digest_text(x) && digest_text(b) == digest_text(y) && digest_text(c) == digest_text(z),
        (IndependentAuthorityV1::ExternalBinding { binding: a, generation: g },
         IndependentAuthorityV1::ExternalBinding { binding: b, generation: h }) =>
            digest_text(a) == digest_text(b) && number(*g) == number(*h),
        _ => false,
    }
}

pub open spec fn same_execution_basis_rule(left: &ExecutionBasisV1, right: &ExecutionBasisV1) -> bool {
    match (left, right) {
        (ExecutionBasisV1::Share { grant: l }, ExecutionBasisV1::Share { grant: r }) =>
            same_family_rule(&l.family, &r.family)
                && number(l.share_revision) == number(r.share_revision)
                && number(l.policy_revision) == number(r.policy_revision)
                && digest_text(&l.target_ancestry) == digest_text(&r.target_ancestry)
                && digest_text(&l.actor) == digest_text(&r.actor)
                && l.capability == r.capability,
        (ExecutionBasisV1::IndependentOwner { owner: a, actor: b, target_ancestry: c, capability: d },
         ExecutionBasisV1::IndependentOwner { owner: x, actor: y, target_ancestry: z, capability: w }) =>
            digest_text(a) == digest_text(x) && digest_text(b) == digest_text(y)
                && digest_text(c) == digest_text(z) && d == w,
        (ExecutionBasisV1::Independent { authority: l, owner: a, actor: b, target_ancestry: c, capability: d },
         ExecutionBasisV1::Independent { authority: r, owner: x, actor: y, target_ancestry: z, capability: w }) =>
            same_independent_authority_rule(l, r) && digest_text(a) == digest_text(x)
                && digest_text(b) == digest_text(y) && digest_text(c) == digest_text(z) && d == w,
        _ => false,
    }
}
}
