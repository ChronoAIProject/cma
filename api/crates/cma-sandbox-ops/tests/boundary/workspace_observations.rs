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

#[tokio::test]
async fn records_the_first_matching_parent_in_the_authority_chain() {
    use cma_sandbox_ops::workspace_worker::failure_observation::record_prepare_failure;
    use layer2_core::sandbox::store::{ClaimedWork, WorkAuthority, WorkLeaseGrant};
    use layer2_core::{sandbox::ProvisioningExecution, WorkspaceId};
    use std::{future::ready, time::Duration};
    use tokio::time::Instant;

    use super::{runtime_authority_fixture, worker_custody::workspace_fixture};

    let (mut parent, _) = runtime_authority_fixture();
    parent.runtime.as_mut().unwrap().provision_generation = Some(7);
    let mut workspace = workspace_fixture(&parent);
    workspace.work.execution = Some(ProvisioningExecution {
        clone_depth: 31,
        command_timeout_seconds: 36,
        total_timeout_seconds: 80,
    });
    let mut later_parent = parent.clone();
    later_parent.runtime.as_mut().unwrap().provision_generation = Some(11);

    let mut foreign = workspace.clone();
    foreign.id = WorkspaceId("workspace-foreign".into());
    let start = Instant::now();
    let foreign = WorkAuthority::new(ClaimedWork::Workspace(Box::new(foreign)), start)
        .with_parent(parent.clone())
        .unwrap();
    let missing = WorkAuthority::new(ClaimedWork::Workspace(Box::new(workspace.clone())), start);
    let first = WorkAuthority::new(ClaimedWork::Workspace(Box::new(workspace.clone())), start)
        .with_parent(parent)
        .unwrap();
    let last = WorkAuthority::new(ClaimedWork::Workspace(Box::new(workspace.clone())), start)
        .with_parent(later_parent)
        .unwrap();

    record_prepare_failure(&mut workspace, Some(INVALID_RECEIPT), true, false);
    assert!(workspace.work.prepare_observations.is_none());
    let renew = || {
        ready(Ok(Some(WorkLeaseGrant {
            expires_at: "2027-01-02T00:00:00Z".into(),
            valid_for: Duration::from_secs(10),
        })))
    };
    foreign
        .run(
            missing.run(
                first.run(
                    last.run(
                        async {
                            record_prepare_failure(
                                &mut workspace,
                                Some(INVALID_RECEIPT),
                                false,
                                false,
                            );
                            assert!(workspace.work.prepare_observations.is_none());
                            let mut missing_receipt = workspace.clone();
                            record_prepare_failure(&mut missing_receipt, None, true, false);
                            assert!(missing_receipt.work.prepare_observations.is_none());
                            record_prepare_failure(
                                &mut workspace,
                                Some(INVALID_RECEIPT),
                                true,
                                true,
                            );
                            let records = workspace.work.prepare_observations.as_ref().unwrap();
                            assert_eq!(records.first.runtime_generation, Some(7));
                            assert_eq!(records.first.observation, INVALID_RECEIPT);
                            assert!(records.terminal.is_none());
                            record_prepare_failure(
                                &mut workspace,
                                Some(INSPECTION_FAILURE),
                                true,
                                false,
                            );
                            let records = workspace.work.prepare_observations.as_ref().unwrap();
                            assert_eq!(records.first.observation, INVALID_RECEIPT);
                            let terminal = records.terminal.as_ref().unwrap();
                            assert_eq!(terminal.runtime_generation, Some(7));
                            assert_eq!(terminal.observation, INSPECTION_FAILURE);
                            Ok(())
                        },
                        renew,
                    ),
                    renew,
                ),
                renew,
            ),
            renew,
        )
        .await
        .unwrap();
}
