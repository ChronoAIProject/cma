use cma_runtime_wire::resource_execution_protocol::{
    checked_lease_result, BarrierRequestV1, ExecutionBasisV1, MemberKey,
    ProtectedCapability, ProtocolError, ProtocolResult, ReceiverChallengeV1, ReceiverKey,
    ReceiverKind,
};
use cma_resource_execution_protocol::{digest_text, number, opaque_id_text};

verus! {
spec fn receive_error(version: u32, start: u64, end: u64) -> Option<ProtocolError> {
    if version != 1 {
        Some(ProtocolError::Unsupported)
    } else if start >= end || start as int + 3000 < end {
        Some(ProtocolError::InvalidIdentity)
    } else {
        None
    }
}

spec fn different_receiver(left: &ReceiverKey, right: &ReceiverKey) -> bool {
    left.kind != right.kind
        || opaque_id_text(&left.instance) != opaque_id_text(&right.instance)
        || digest_text(&left.incarnation) != digest_text(&right.incarnation)
        || opaque_id_text(&left.boot) != opaque_id_text(&right.boot)
}

spec fn expected_lease_result(
    challenge: &ReceiverChallengeV1, check: Option<(bool, u64)>,
) -> ProtocolResult<()> {
    match receive_error(challenge.protocol, challenge.created_tick_ms, challenge.deadline_tick_ms) {
        Some(error) => Err(error),
        None => match check {
            Some((false, _)) => Err(ProtocolError::AudienceMismatch),
            Some((true, tick)) if tick < challenge.created_tick_ms || tick >= challenge.deadline_tick_ms
                => Err(ProtocolError::Expired),
            _ => Ok(()),
        },
    }
}

pub fn check_typed_execution_capability(operation: ExecutionOperation) {
    let observed = operation.capability();
    let ghost expected = match operation {
        ExecutionOperation::Prompt | ExecutionOperation::RecoverablePrompt | ExecutionOperation::Steer
            => ProtectedCapability::Prompt,
        ExecutionOperation::PermissionAnswer => ProtectedCapability::ResolveApproval,
        _ => ProtectedCapability::OperateAgent,
    };
    assert(observed == expected); // checks execution_operation_capability_rule with check_typed_execution_capability in receiver_authority::execution_and_release_use_separate_audiences_and_grant_revisions
}

pub fn check_typed_receiver_identity(left: &ReceiverKey, right: &ReceiverKey) {
    let observed = left.same_receiver(right);
    assert(observed == !different_receiver(left, right)); // checks receiver_keys_match with check_typed_receiver_identity in receiver_lease::receiver_lease_keeps_bounds_and_refusal_order
}

pub fn check_typed_challenge_admission(challenge: &ReceiverChallengeV1) {
    let observed = challenge.validate();
    assert(observed == expected_lease_result(challenge, None)); // checks receiver_challenge_admission with check_typed_challenge_admission in receiver_lease::receiver_lease_keeps_bounds_and_refusal_order
}

pub fn check_typed_challenge_clock(challenge: &ReceiverChallengeV1, receiver: &ReceiverKey, tick: u64) {
    let observed = challenge.check_at(receiver, tick);
    assert(observed == expected_lease_result(challenge, Some((!different_receiver(&challenge.receiver, receiver), tick)))); // checks receiver_challenge_clock_rule with check_typed_challenge_clock in receiver_lease::receiver_lease_keeps_bounds_and_refusal_order
}

pub fn check_typed_challenge_result(challenge: &ReceiverChallengeV1, check: Option<(bool, u64)>) {
    let observed = checked_lease_result(challenge, check);
    assert(observed == expected_lease_result(challenge, check)); // checks receiver_challenge_result_rule with check_typed_challenge_result in receiver_lease::receiver_lease_keeps_bounds_and_refusal_order
}

pub fn check_typed_share_revision(basis: &ExecutionBasisV1) {
    let observed = basis.validate();
    let ghost refused = match basis {
        ExecutionBasisV1::Share { grant } => number(grant.share_revision) > number(grant.policy_revision),
        _ => false,
    };
    assert(observed == if refused { Err(ProtocolError::InvalidIdentity) } else { Ok(()) }); // checks execution_basis_validation_rule with check_typed_share_revision in receiver_authority::execution_and_release_use_separate_audiences_and_grant_revisions
}

pub fn check_basis_capability(basis: &ExecutionBasisV1) {
    let observed = basis.capability();
    let ghost expected = match basis {
        ExecutionBasisV1::Share { grant } => grant.capability,
        ExecutionBasisV1::Independent { capability, .. }
        | ExecutionBasisV1::IndependentOwner { capability, .. } => *capability,
    };
    assert(observed == expected); // checks basis_capability_rule with check_basis_capability in receiver_authority::execution_and_release_use_separate_audiences_and_grant_revisions
}

pub fn check_basis_family(basis: &ExecutionBasisV1) {
    let observed = basis.family();
    assert(observed == match basis { ExecutionBasisV1::Share { grant } => Some(&grant.family), _ => None }); // checks basis_family_rule with check_basis_family in receiver_authority::execution_and_release_use_separate_audiences_and_grant_revisions
}

spec fn wrong_receiver_audience(member: &MemberKey) -> bool {
    match member {
        MemberKey::Execution { execution } => execution.receiver.kind == ReceiverKind::ReleaseProducer,
        MemberKey::Release { release } => release.receiver.kind == ReceiverKind::Runtime,
    }
}

pub fn check_member_receiver(member: &MemberKey) {
    let observed = member.receiver();
    let ghost expected = match member {
        MemberKey::Execution { execution } => &execution.receiver,
        MemberKey::Release { release } => &release.receiver,
    };
    assert(observed == expected); // checks member_receiver_rule with check_member_receiver in receiver_authority::execution_and_release_use_separate_audiences_and_grant_revisions
}

pub fn check_typed_member_audience(member: &MemberKey) {
    let observed = member.validate();
    assert(observed == if wrong_receiver_audience(member) { Err(ProtocolError::AudienceMismatch) } else { Ok(()) }); // checks member_identity_rule with check_typed_member_audience in receiver_authority::member_and_share_boundaries_cover_generation_edges
}

pub fn check_typed_barrier_admission(request: &BarrierRequestV1) {
    let observed = request.validate();
    let ghost expected = match (request.protocol == 1, wrong_receiver_audience(&request.member)) {
        (false, _) => Err(ProtocolError::Unsupported),
        (true, true) => Err(ProtocolError::AudienceMismatch),
        (true, false) => Ok(()),
    };
    assert(observed == expected); // checks barrier_admission_rule with check_typed_barrier_admission in receiver_authority::execution_and_release_use_separate_audiences_and_grant_revisions
}
}
