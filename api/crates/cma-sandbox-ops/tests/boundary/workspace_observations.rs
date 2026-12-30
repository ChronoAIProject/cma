use cma_sandbox_ops::workspace_worker::{
    observation_rules::{
        workspace_observation_capture, workspace_observation_claim_matches,
        workspace_observation_write, WorkspaceObservationCapture, WorkspaceObservationWrite,
    },
    observations::{
        observe_prepare_rpc, rpc_failure_observation, INSPECTION_FAILURE, INVALID_RECEIPT,
    },
};
use layer3_adapter::workspace_prepare_observation::{Code, Observation, Stage};

#[test]
fn rpc_observation_keeps_exact_correlated_fields() {
    let received = Observation {
        stage: Stage::RecoveryRpc,
        code: Code::WorkspaceRecoveryAttemptFailed,
        wire_retryable: Some(false),
    };
    assert_eq!(
        rpc_failure_observation(Some(received), Stage::PrepareRpc),
        Observation {
            stage: Stage::RecoveryRpc,
            code: Code::WorkspaceRecoveryAttemptFailed,
            wire_retryable: Some(false),
        },
    );
    assert_eq!(
        rpc_failure_observation(None, Stage::PrepareRpc),
        Observation {
            stage: Stage::PrepareRpc,
            code: Code::Unknown,
            wire_retryable: None,
        },
    );
    assert_eq!(
        INSPECTION_FAILURE,
        Observation {
            stage: Stage::RuntimeInspection,
            code: Code::Local,
            wire_retryable: None,
        },
    );
    assert_eq!(
        INVALID_RECEIPT,
        Observation {
            stage: Stage::ReceiptValidation,
            code: Code::InvalidReceipt,
            wire_retryable: None,
        },
    );
}

#[tokio::test]
async fn prepare_observation_preserves_the_future_result_with_either_setting() {
    use std::cell::Cell;
    assert_eq!(
        workspace_observation_capture(true),
        WorkspaceObservationCapture::Observe
    );
    assert_eq!(
        workspace_observation_capture(false),
        WorkspaceObservationCapture::PassThrough
    );
    let calls = Cell::new(0);
    for enabled in [false, true] {
        let output = observe_prepare_rpc(enabled, async {
            calls.set(calls.get() + 1);
            "result"
        })
        .await;
        assert_eq!(output, ("result", None));
    }
    assert_eq!(calls.get(), 2);
}

#[test]
fn only_the_same_workspace_claim_can_supply_parent_evidence() {
    assert!(workspace_observation_claim_matches(
        Some("workspace"),
        "workspace"
    ));
    assert!(!workspace_observation_claim_matches(
        Some("other"),
        "workspace"
    ));
    assert!(!workspace_observation_claim_matches(None, "workspace"));
}

#[test]
fn retryable_failure_never_writes_terminal_evidence() {
    use WorkspaceObservationWrite::{Disabled, FirstFailure, TerminalFailure};
    assert_eq!(workspace_observation_write(false, true), Disabled);
    assert_eq!(workspace_observation_write(false, false), Disabled);
    assert_eq!(workspace_observation_write(true, true), FirstFailure);
    assert_eq!(workspace_observation_write(true, false), TerminalFailure);
}
