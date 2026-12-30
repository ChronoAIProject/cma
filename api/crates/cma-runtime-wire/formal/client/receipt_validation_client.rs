use cma_runtime_wire::resource_execution_protocol::*;
use cma_resource_execution_protocol::{generation_in_domain, digest_text as retained_digest, opaque_id_text as retained_id, number as retained_number};

verus! {

pub fn check_release_identity(left: &ReleaseKey, right: &ReleaseKey) {
    let actual = same_release(left, right);
    let receiver = left.receiver.same_receiver(&right.receiver);
    assert(actual == (receiver && retained_id(&left.response_id) == retained_id(&right.response_id) && retained_digest(&left.content_fingerprint) == retained_digest(&right.content_fingerprint))); // checks same_release_rule with check_release_identity in receiver_authority::release_permits_require_exact_successor_evidence
}

pub fn check_member_identity(left: &MemberKey, right: &MemberKey) {
    let actual = same_member(left, right);
    let expected = match (left, right) {
        (MemberKey::Release { release: l }, MemberKey::Release { release: r }) => same_release(l, r),
        (MemberKey::Execution { execution: l }, MemberKey::Execution { execution: r }) => {
            let receiver = l.receiver.same_receiver(&r.receiver);
            let ghost ids = (retained_id(&l.command_id), retained_id(&l.prompt_id), retained_id(&l.turn_id), retained_id(&l.agent_id))
                == (retained_id(&r.command_id), retained_id(&r.prompt_id), retained_id(&r.turn_id), retained_id(&r.agent_id));
            let ghost sequences = (retained_number(l.dispatch_sequence), retained_number(l.attempt)) == (retained_number(r.dispatch_sequence), retained_number(r.attempt));
            assert(actual == (receiver && ids && sequences && retained_digest(&l.command_fingerprint) == retained_digest(&r.command_fingerprint))); // checks same_member_rule with check_member_identity in receiver_authority::barrier_and_finality_receipts_preserve_refusal_order
            return;
        }
        _ => false,
    };
    assert(actual == expected);
}

pub fn check_family_identity(left: &GrantFamilyKey, right: &GrantFamilyKey) {
    let actual = same_family(left, right);
    let ghost expected = (retained_digest(&left.origin), retained_id(&left.share_id), retained_number(left.generation))
        == (retained_digest(&right.origin), retained_id(&right.share_id), retained_number(right.generation));
    assert(actual == expected); // checks same_family_rule with check_family_identity in receiver_authority::barrier_and_finality_receipts_preserve_refusal_order
}

pub fn check_barrier_identity(left: &BarrierRequestV1, right: &BarrierRequestV1) {
    let actual = same_barrier_request(left, right);
    let family = same_family(&left.revocation.family, &right.revocation.family);
    let member = same_member(&left.member, &right.member);
    let ghost digest_values = (retained_digest(&left.registration), retained_digest(&left.revocation.operation_id))
        == (retained_digest(&right.registration), retained_digest(&right.revocation.operation_id));
    assert(actual == (family && member && digest_values && left.reason == right.reason && left.protocol == right.protocol && retained_number(left.revocation.watermark) == retained_number(right.revocation.watermark))); // checks same_barrier_request_rule with check_barrier_identity in receiver_authority::barrier_and_finality_receipts_preserve_refusal_order
}

pub fn check_capability_identity(left: ProtectedCapability, right: ProtectedCapability) {
    let actual = same_capability(left, right);
    assert(actual == (left == right)); // checks same_capability_rule with check_capability_identity in receiver_authority::release_permits_require_exact_successor_evidence
}

pub fn check_independent_identity(left: &IndependentAuthorityV1, right: &IndependentAuthorityV1) {
    let actual = same_independent_authority(left, right);
    let ghost expected = match (left, right) {
        (IndependentAuthorityV1::GlobalOperator, IndependentAuthorityV1::GlobalOperator) => true,
        (IndependentAuthorityV1::ExternalBinding { binding: l, generation: l_epoch }, IndependentAuthorityV1::ExternalBinding { binding: r, generation: r_epoch }) =>
            (retained_digest(l), retained_number(*l_epoch)) == (retained_digest(r), retained_number(*r_epoch)),
        (IndependentAuthorityV1::OwningOrganization { issuer: l, organization: l_org, role: l_role }, IndependentAuthorityV1::OwningOrganization { issuer: r, organization: r_org, role: r_role }) =>
            (retained_digest(l), retained_digest(l_org), retained_digest(l_role)) == (retained_digest(r), retained_digest(r_org), retained_digest(r_role)),
        _ => false,
    };
    assert(actual == expected); // checks same_independent_authority_rule with check_independent_identity in receiver_authority::release_permits_require_exact_successor_evidence
}

pub fn check_basis_identity(left: &ExecutionBasisV1, right: &ExecutionBasisV1) {
    use ExecutionBasisV1::*;
    let actual = same_execution_basis(left, right);
    let ghost expected = match (left, right) {
        (Share { grant: l }, Share { grant: r }) => same_family_rule(&l.family, &r.family)
            && (retained_number(l.share_revision), retained_number(l.policy_revision), retained_digest(&l.target_ancestry), retained_digest(&l.actor), l.capability)
                == (retained_number(r.share_revision), retained_number(r.policy_revision), retained_digest(&r.target_ancestry), retained_digest(&r.actor), r.capability),
        (IndependentOwner { owner: a, actor: b, target_ancestry: c, capability: d }, IndependentOwner { owner: x, actor: y, target_ancestry: z, capability: w }) =>
            (retained_digest(a), retained_digest(b), retained_digest(c), d) == (retained_digest(x), retained_digest(y), retained_digest(z), w),
        (Independent { authority: l, owner: a, actor: b, target_ancestry: c, capability: d }, Independent { authority: r, owner: x, actor: y, target_ancestry: z, capability: w }) =>
            same_independent_authority_rule(l, r) && (retained_digest(a), retained_digest(b), retained_digest(c), d) == (retained_digest(x), retained_digest(y), retained_digest(z), w),
        _ => false,
    };
    assert(actual == expected); // checks same_execution_basis_rule with check_basis_identity in receiver_authority::release_permits_require_exact_successor_evidence
}

pub fn check_barrier_receipt(receipt: &BarrierReceiptV1, request: &BarrierRequestV1) {
    let actual = receipt.validate_for(request);
    let request_check = request.validate();
    let exact = same_barrier_request(&receipt.request, request);
    let ghost expected = match (receipt.protocol, request_check) {
        (1, Ok(())) if exact && retained_number(receipt.durable_watermark) == retained_number(request.revocation.watermark) => Ok(()),
        (1, Ok(())) => Err(ProtocolError::EvidenceMismatch),
        (1, Err(error)) => Err(error),
        _ => Err(ProtocolError::Unsupported),
    };
    assert(actual == expected); // checks barrier_receipt_rule with check_barrier_receipt in receiver_authority::barrier_and_finality_receipts_preserve_refusal_order
}

pub fn check_quiescence(state: &QuiescenceV1) {
    let actual = state.validate();
    let effects = state.effects.validate();
    let ghost refused = effects.is_err() || !state.submitters_closed || !state.output_closed
        || !state.descendants_absent || !state.queues_purged || !state.pending_local_effects_settled;
    assert(actual == (if refused { Err(ProtocolError::EvidenceMismatch) } else { Ok(()) })); // checks quiescence_rule with check_quiescence in receiver_authority::barrier_and_finality_receipts_preserve_refusal_order
}

pub fn check_stop_receipt(receipt: &StopReceiptV1, request: &BarrierRequestV1) {
    use cma_resource_execution_protocol::number;
    let actual = receipt.validate_for(request);
    let barrier = receipt.barrier.validate_for(request);
    let quiescence = receipt.quiescence.validate();
    let ghost expected = match (receipt.protocol, barrier, &request.member) {
        (1, Ok(()), MemberKey::Execution { .. }) if number(receipt.stop_sequence) > number(receipt.barrier.barrier_sequence) => quiescence,
        (1, Ok(()), _) => Err(ProtocolError::EvidenceMismatch),
        (1, Err(error), _) => Err(error),
        _ => Err(ProtocolError::Unsupported),
    };
    assert(actual == expected); // checks stop_receipt_rule with check_stop_receipt in receiver_authority::barrier_and_finality_receipts_preserve_refusal_order
}

pub fn check_release_receipt(receipt: &ReleaseReceiptV1, request: &BarrierRequestV1) {
    use cma_resource_execution_protocol::number;
    let actual = receipt.validate_for(request);
    let barrier = receipt.barrier.validate_for(request);
    let ghost expected = match (receipt.protocol, barrier, &request.member) {
        (1, Ok(()), MemberKey::Release { .. }) if number(receipt.close_sequence) > number(receipt.barrier.barrier_sequence)
            && receipt.transport_drained && receipt.pending_chunks_discarded && receipt.producers_closed => Ok(()),
        (1, Ok(()), _) => Err(ProtocolError::EvidenceMismatch),
        (1, Err(error), _) => Err(error),
        _ => Err(ProtocolError::Unsupported),
    };
    assert(actual == expected); // checks release_receipt_rule with check_release_receipt in receiver_authority::barrier_and_finality_receipts_preserve_refusal_order
}

pub fn check_release_permit(permit: &ReleasePermitV1) {
    use ProtectedCapability::*;
    let actual = permit.validate();
    let basis = permit.basis.validate();
    let challenge = permit.challenge.validate();
    let capability = permit.basis.capability();
    let directed = permit.release.receiver.same_receiver(&permit.challenge.receiver);
    let ghost expected = match (permit.protocol, basis, challenge, permit.release.receiver.kind) {
        (1, Err(error), _, _) | (1, Ok(()), Err(error), _) => Err(error),
        (1, Ok(()), Ok(()), ReceiverKind::Runtime) => Err(ProtocolError::AudienceMismatch),
        (1, Ok(()), Ok(()), _) if directed
            && !(capability is Prompt || capability is ResolveApproval || capability is OperateAgent) => Ok(()),
        (1, Ok(()), Ok(()), _) => Err(ProtocolError::EvidenceMismatch),
        _ => Err(ProtocolError::Unsupported),
    };
    assert(actual == expected); // checks release_permit_rule with check_release_permit in receiver_authority::release_permits_require_exact_successor_evidence
}

pub fn check_release_successor(permit: &ReleasePermitV1, previous: &ReleasePermitV1)
    requires generation_in_domain(previous.sequence),
{
    use cma_resource_execution_protocol::number;
    let actual = permit.validate_after(previous);
    let current_check = permit.validate();
    let earlier_check = previous.validate();
    let release = same_release(&permit.release, &previous.release);
    let basis = same_execution_basis(&permit.basis, &previous.basis);
    let ghost same = release && basis && retained_digest(&permit.registration) == retained_digest(&previous.registration);
    let ghost expected = match (current_check, earlier_check, same) {
        (Err(error), _, _) | (Ok(()), Err(error), _) => Err(error),
        (Ok(()), Ok(()), false) => Err(ProtocolError::EvidenceMismatch),
        (Ok(()), Ok(()), true) if number(previous.sequence) == 9_223_372_036_854_775_807 =>
            Err(ProtocolError::InvalidIdentity),
        (Ok(()), Ok(()), true) if number(permit.sequence) as int == 1 + number(previous.sequence) as int
            && retained_id(&permit.challenge.nonce) != retained_id(&previous.challenge.nonce)
            && previous.challenge.created_tick_ms < permit.challenge.created_tick_ms
            && previous.challenge.deadline_tick_ms < permit.challenge.deadline_tick_ms => Ok(()),
        _ => Err(ProtocolError::EvidenceMismatch),
    };
    assert(actual == expected); // checks release_successor_rule with check_release_successor in receiver_authority::release_permits_require_exact_successor_evidence
}

}
