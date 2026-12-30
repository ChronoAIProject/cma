pub use cma_resource_execution_protocol::{digest_text, number, opaque_id_text};
verus! {
pub use input_checks::{barrier_request_rule, execution_capability, execution_capability_rule,
    member_audience_rule, share_revision_rule, validate_barrier_request, validate_member_audience,
    validate_share_revisions};
pub use lease::{lease_status, receiver_lease_rule, LeaseStatus};
pub use lease_result::checked_lease_result;

pub open spec fn execution_operation_capability_rule(operation: ExecutionOperation) -> ProtectedCapability {
    if operation is PermissionAnswer {
        ProtectedCapability::ResolveApproval
    } else if operation is Configure || operation is ContextChange {
        ProtectedCapability::OperateAgent
    } else {
        ProtectedCapability::Prompt
    }
}

pub open spec fn receiver_challenge_admission(challenge: &ReceiverChallengeV1) -> ProtocolResult<()> {
    receiver_challenge_result_rule(challenge, None)
}

pub open spec fn receiver_challenge_clock_rule(
    challenge: &ReceiverChallengeV1, receiver: &ReceiverKey, tick: u64,
) -> ProtocolResult<()> {
    receiver_challenge_result_rule(challenge, Some((receiver_keys_match(&challenge.receiver, receiver), tick)))
}

pub open spec fn receiver_challenge_result_rule(
    challenge: &ReceiverChallengeV1, directed: Option<(bool, u64)>,
) -> ProtocolResult<()> {
    let span = challenge.deadline_tick_ms as int - challenge.created_tick_ms as int;
    if challenge.protocol != 1 {
        Err(ProtocolError::Unsupported)
    } else if !(1 <= span <= 3000) {
        Err(ProtocolError::InvalidIdentity)
    } else if directed is Some && !directed->Some_0.0 {
        Err(ProtocolError::AudienceMismatch)
    } else if directed is Some
        && !(challenge.created_tick_ms <= directed->Some_0.1 < challenge.deadline_tick_ms) {
        Err(ProtocolError::Expired)
    } else {
        Ok(())
    }
}
}
