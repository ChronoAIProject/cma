//! Construct retained Agent requests and match the durable completion before registry staging.
use layer2_core::sandbox::{
    agent_capacity_recovery::{
        ports::RecoveryError,
        state::{RecoveryPhase, RecoveryTarget, RecoveryWork},
    },
    Agent,
};
use layer3_adapter::{
    agent_capacity_recovery::{CapacityRecoveryRequest, RetainedAgentTarget},
    RuntimeHandle,
};

use super::capacity_rules::{
    capacity_boot, matches_capacity_fence, matches_capacity_identity, recovery_completion,
    CapacityIdentity, RecoveryCompletion,
};

// formal: blocked — Carry exactly the recorded Agent, conversation, boot and Open receipt. | RecoveryWork validation and key construction, UUID generation and adapter wire types | Identity, fence and boot selection are proved before the request may be used. | capacity_recovery::retained_request_refuses_displaced_agent_and_fence
pub fn native_recovery_request(
    work: &RecoveryWork,
    target: &RecoveryTarget,
    agent: &Agent,
    fence: u64,
) -> Result<CapacityRecoveryRequest, RecoveryError> {
    work.validate()?;
    if !matches_capacity_identity(
        CapacityIdentity {
            agent: agent.id.as_str(),
            creation_key: &agent.creation_key,
            creation_fingerprint: &agent.creation_fingerprint,
            conversation: agent.conversation.conversation_id.as_deref(),
            generation: agent.conversation.runtime_generation,
            active_turn: agent.conversation.active_turn,
        },
        CapacityIdentity {
            agent: target.agent_id.as_str(),
            creation_key: &target.creation_key,
            creation_fingerprint: &target.creation_fingerprint,
            conversation: Some(&target.conversation_id),
            generation: Some(target.conversation_generation),
            active_turn: target.active_turn,
        },
    ) || !matches_capacity_fence(fence, agent.work.next_fence, work.next_fence)
    {
        return Err(RecoveryError::Conflict);
    }
    let operation_key = work.request.key()?;
    let challenge = uuid::Uuid::new_v4().simple().to_string();
    let (boot, provision_generation) = capacity_boot(
        target.runtime.boot_id.as_deref(),
        target.runtime.provision_generation,
    )
    .ok_or(RecoveryError::InvalidEvidence)?;
    let request = CapacityRecoveryRequest {
        operation_key,
        writer_fence: fence,
        challenge,
        target: RetainedAgentTarget {
            sandbox_id: agent.sandbox_id.to_string(),
            agent_id: target.agent_id.to_string(),
            runtime: RuntimeHandle::new(&target.runtime.runtime_id),
            boot_id: boot.to_owned(),
            provision_generation,
            home_identity: target.home_identity.clone(),
            conversation_id: target.conversation_id.clone(),
            conversation_generation: target.conversation_generation,
            original_open_operation: target.original_open.operation_id.clone(),
            original_open_sha256: target.original_open.request_sha256.clone(),
            active_turn: target.active_turn,
        },
    };
    request
        .validate()
        .map_err(|_| RecoveryError::InvalidEvidence)?;
    Ok(request)
}

// formal: blocked — Require the exact committed completion witness before staging a writer. | RecoveryWork validation and structural equality over owned Agent lease, target, request and timestamp records | recovery_completion proves whether the witness may advance and its exact revision. | capacity_recovery::completion_requires_the_exact_transition_before_activation
pub fn validate_recovery_completion(
    attached: &RecoveryWork,
    completed: &RecoveryWork,
) -> Result<(), RecoveryError> {
    completed.validate()?;
    let mut expected = attached.clone();
    match recovery_completion(
        attached.phase == RecoveryPhase::Attaching,
        attached.revision,
    ) {
        RecoveryCompletion::Retained => {}
        RecoveryCompletion::Finish { revision } => {
            expected.phase = RecoveryPhase::Completed;
            expected.revision = revision;
            expected.lease = None;
            expected.completed_at = completed.completed_at.clone();
        }
        RecoveryCompletion::Overflow => return Err(RecoveryError::InvalidEvidence),
    }
    if completed != &expected {
        return Err(RecoveryError::InvalidEvidence);
    }
    Ok(())
}
