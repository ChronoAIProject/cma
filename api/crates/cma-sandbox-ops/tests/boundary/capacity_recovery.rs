use cma_sandbox_ops::agent_worker::capacity_request::{
    native_recovery_request, validate_recovery_completion,
};
use layer2_core::sandbox::{
    agent_capacity_recovery::{
        ports::RecoveryError,
        state::{
            OriginalOpenReceipt, RecoveryPhase, RecoveryRequest, RecoveryTarget, RecoveryWork,
        },
    },
    Agent, AgentWorkLease,
};

use super::{retained_agent_fixture::agent_fixture, runtime_authority_fixture};

const AT: &str = "2026-09-05T00:00:00Z";

#[test]
fn retained_request_refuses_displaced_agent_and_fence() {
    let (mut agent, mut work) = recovery_fixture();
    let request = native_recovery_request(&work, &work.target, &agent, 6).unwrap();
    assert_eq!(request.target.agent_id, "agent-original");
    assert_eq!(request.target.sandbox_id, "sbx_retained");
    assert_eq!(request.target.runtime.as_str(), "runtime-old");
    assert_eq!(request.target.boot_id, "a".repeat(32));
    assert_eq!(request.target.provision_generation, 1);
    assert_eq!(
        request.target.conversation_id,
        "conversation-lifecycle-queue"
    );
    assert_eq!(request.target.conversation_generation, 3);
    assert_eq!(request.target.active_turn, Some(4));
    assert_eq!(
        request.target.original_open_operation,
        "agent:agent-original:open:v1"
    );
    assert_eq!(request.target.original_open_sha256, "b".repeat(64));
    assert_eq!(request.writer_fence, 6);
    assert_eq!(request.challenge.len(), 32);
    assert_eq!(
        native_recovery_request(&work, &work.target, &agent, 6)
            .unwrap()
            .operation_key,
        request.operation_key,
    );

    assert_eq!(
        native_recovery_request(&work, &work.target, &agent, 5),
        Err(RecoveryError::Conflict),
    );
    agent.conversation.active_turn = None;
    assert_eq!(
        native_recovery_request(&work, &work.target, &agent, 6),
        Err(RecoveryError::Conflict),
    );
    agent.conversation.active_turn = Some(4);
    work.target.runtime.boot_id = None;
    assert_eq!(
        native_recovery_request(&work, &work.target, &agent, 6),
        Err(RecoveryError::InvalidEvidence),
    );
}

#[test]
fn completion_requires_the_exact_transition_before_activation() {
    let (_, mut attached) = recovery_fixture();
    let mut completed = attached.clone();
    completed.phase = RecoveryPhase::Completed;
    completed.revision = 9;
    completed.completed_at = Some(AT.into());
    completed.lease = None;
    assert_eq!(validate_recovery_completion(&attached, &completed), Ok(()));
    assert_eq!(validate_recovery_completion(&completed, &completed), Ok(()));

    completed.target.active_turn = None;
    assert_eq!(
        validate_recovery_completion(&attached, &completed),
        Err(RecoveryError::InvalidEvidence),
    );
    completed.target.active_turn = Some(4);
    completed.revision = 10;
    assert_eq!(
        validate_recovery_completion(&attached, &completed),
        Err(RecoveryError::InvalidEvidence),
    );
    attached.revision = u64::MAX;
    assert_eq!(
        validate_recovery_completion(&attached, &completed),
        Err(RecoveryError::InvalidEvidence),
    );
}

pub(super) fn recovery_fixture() -> (Agent, RecoveryWork) {
    let (sandbox, status) = runtime_authority_fixture();
    let mut agent = agent_fixture();
    agent.work.next_fence = 7;
    agent.conversation.active_turn = Some(4);
    let work = RecoveryWork {
        format_version: 1,
        request: RecoveryRequest {
            agent_id: agent.id.clone(),
            creation_key: agent.creation_key.clone(),
            creation_fingerprint: agent.creation_fingerprint.clone(),
            failure_seq: 5,
            requested_at: AT.into(),
        },
        target: RecoveryTarget {
            agent_id: agent.id.clone(),
            creation_key: agent.creation_key.clone(),
            creation_fingerprint: agent.creation_fingerprint.clone(),
            conversation_id: "conversation-lifecycle-queue".into(),
            conversation_generation: 3,
            runtime: sandbox.runtime.unwrap(),
            home_identity: status.home_identity,
            original_open: OriginalOpenReceipt::new(
                "agent:agent-original:open:v1".into(),
                "b".repeat(64),
                AT.into(),
            ),
            active_turn: Some(4),
            input_sha256: "c".repeat(64),
        },
        phase: RecoveryPhase::Attaching,
        revision: 8,
        attempts: 1,
        next_fence: 7,
        lease: Some(AgentWorkLease {
            holder: "worker".into(),
            fence: 6,
            expires_at: "2026-09-05T00:00:30Z".into(),
        }),
        ready_at: AT.into(),
        completed_at: None,
    };
    (agent, work)
}
