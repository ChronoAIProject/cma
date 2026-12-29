use cma_resource_execution_protocol::{digest_text, number, opaque_id_text};

verus! {
pub open spec fn receiver_keys_match(key: &ReceiverKey, other: &ReceiverKey) -> bool {
    &&& key.kind == other.kind
    &&& opaque_id_text(&key.instance) == opaque_id_text(&other.instance)
    &&& digest_text(&key.incarnation) == digest_text(&other.incarnation)
    &&& opaque_id_text(&key.boot) == opaque_id_text(&other.boot)
}

pub open spec fn member_receiver_rule(member: &MemberKey) -> &ReceiverKey {
    match member {
        MemberKey::Execution { execution } => &execution.receiver,
        MemberKey::Release { release } => &release.receiver,
    }
}

pub open spec fn member_identity_rule(member: &MemberKey) -> ProtocolResult<()> {
    if (member is Execution) == (member_receiver_rule(member).kind is Runtime) {
        Ok(())
    } else {
        Err(ProtocolError::AudienceMismatch)
    }
}

pub open spec fn execution_basis_validation_rule(basis: &ExecutionBasisV1) -> ProtocolResult<()> {
    match basis {
        ExecutionBasisV1::Share { grant } if number(grant.policy_revision) < number(grant.share_revision)
            => Err(ProtocolError::InvalidIdentity),
        _ => Ok(()),
    }
}

pub open spec fn basis_capability_rule(basis: &ExecutionBasisV1) -> ProtectedCapability {
    match basis {
        ExecutionBasisV1::Independent { capability, .. } => *capability,
        ExecutionBasisV1::IndependentOwner { capability, .. } => *capability,
        ExecutionBasisV1::Share { grant } => grant.capability,
    }
}

pub open spec fn basis_family_rule(basis: &ExecutionBasisV1) -> Option<&GrantFamilyKey> {
    if let ExecutionBasisV1::Share { grant } = basis {
        Some(&grant.family)
    } else {
        None
    }
}
}
