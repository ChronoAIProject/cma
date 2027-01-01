use cma_runtime_wire::agent_capacity_recovery::{
    CapacityRecoveryConfirmation, CapacityRecoveryError, CapacityRecoveryRequest,
    ConfirmedAgentState, RetainedAgentTarget, RetainedOutputBoundary,
};
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_adapter::hosted_capacity_recovery::reattach;
use std::future::ready;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::mpsc;

#[tokio::test]
async fn native_driver_refuses_before_dispatch_and_invokes_once() {
    let mut request = CapacityRecoveryRequest {
        operation_key: "capacity-recovery:fixture".into(),
        writer_fence: 7,
        challenge: "f".repeat(32),
        target: RetainedAgentTarget {
            sandbox_id: "sandbox".into(),
            agent_id: "agent".into(),
            runtime: RuntimeHandle::new("retained-runtime"),
            boot_id: "b".repeat(32),
            provision_generation: 9,
            home_identity: "h".repeat(43),
            conversation_id: "retained-native".into(),
            conversation_generation: 2,
            original_open_operation: "agent:agent:open:v1".into(),
            original_open_sha256: "c".repeat(64),
            active_turn: None,
        },
    };
    let confirmation = CapacityRecoveryConfirmation {
        request: request.clone(),
        native_state: ConfirmedAgentState::Idle,
        output: RetainedOutputBoundary {
            stream_id: "retained-output".into(),
            acknowledged_through: 12,
            first_retained: 13,
            observed_through: 15,
        },
    };
    let calls = AtomicUsize::new(0);
    let (updates, _receiver) = mpsc::channel::<u8>(1);
    let invoke = |native, _updates| {
        calls.fetch_add(1, Ordering::SeqCst);
        ready(Ok((native, confirmation.clone())))
    };

    request.writer_fence = 0;
    assert_eq!(
        reattach(Some(31), &request, updates.clone(), invoke).await,
        Err(CapacityRecoveryError::IdentityConflict)
    );
    request.writer_fence = 7;
    assert_eq!(
        reattach(None, &request, updates.clone(), invoke).await,
        Err(CapacityRecoveryError::Unsupported)
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        reattach(Some(31), &request, updates.clone(), invoke).await,
        Ok((31, confirmation.clone()))
    );
    let failed = reattach(Some(31), &request, updates, |_, _| {
        calls.fetch_add(1, Ordering::SeqCst);
        ready(Err::<(u64, CapacityRecoveryConfirmation), _>(
            CapacityRecoveryError::Unavailable,
        ))
    })
    .await;
    assert_eq!(failed, Err(CapacityRecoveryError::Unavailable));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}
