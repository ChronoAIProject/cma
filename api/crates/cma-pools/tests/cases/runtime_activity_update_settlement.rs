use cma_pools::runtime_activity_update_settlement::{
    runtime_activity_update_phase, runtime_activity_update_receipt_matches,
    runtime_activity_update_settled, RuntimeActivityUpdateLease, RuntimeActivityUpdateReceipt,
};
use cma_sandbox_domain::{status::SandboxStatus, OpExecPhase};

#[test]
fn runtime_activity_image_settlement_uses_its_original_evidence() {
    use OpExecPhase::{Executing, FencingRollback};
    use SandboxStatus::{Active, Failed, Paused};

    assert_eq!(
        runtime_activity_update_phase(Active, Some(false)),
        Some(Executing)
    );
    assert_eq!(
        runtime_activity_update_phase(Active, Some(true)),
        Some(FencingRollback)
    );
    assert_eq!(
        runtime_activity_update_phase(Paused, Some(true)),
        Some(FencingRollback)
    );
    assert_eq!(runtime_activity_update_phase(Paused, Some(false)), None);
    assert_eq!(runtime_activity_update_phase(Active, None), None);
    assert_eq!(runtime_activity_update_phase(Failed, Some(true)), None);

    let lease = RuntimeActivityUpdateLease {
        phase: FencingRollback,
        operation_id: "image-update",
        fence: 9,
        originating_fence: 5,
    };
    let receipt = RuntimeActivityUpdateReceipt {
        committed_phase: Some(FencingRollback),
        terminal_fence: Some(9),
        target_operation_id: Some("image-update"),
        target_originating_fence: Some(5),
        result_originating_fence: Some(5),
        target_image: Some("image-next"),
        result_image: Some("image-next"),
    };
    assert!(runtime_activity_update_receipt_matches(
        FencingRollback,
        &lease,
        &receipt
    ));
    assert!(!runtime_activity_update_receipt_matches(
        FencingRollback,
        &RuntimeActivityUpdateLease {
            phase: Executing,
            ..lease
        },
        &receipt
    ));

    for wrong in [
        RuntimeActivityUpdateReceipt {
            committed_phase: Some(Executing),
            ..receipt
        },
        RuntimeActivityUpdateReceipt {
            terminal_fence: Some(8),
            ..receipt
        },
        RuntimeActivityUpdateReceipt {
            target_operation_id: Some("other-operation"),
            ..receipt
        },
        RuntimeActivityUpdateReceipt {
            target_originating_fence: Some(9),
            ..receipt
        },
        RuntimeActivityUpdateReceipt {
            result_originating_fence: Some(9),
            ..receipt
        },
        RuntimeActivityUpdateReceipt {
            result_image: Some("image-old"),
            ..receipt
        },
        RuntimeActivityUpdateReceipt {
            target_image: None,
            result_image: None,
            ..receipt
        },
    ] {
        assert!(!runtime_activity_update_receipt_matches(
            FencingRollback,
            &lease,
            &wrong
        ));
    }
    assert!(runtime_activity_update_settled(
        Active,
        Some(true),
        &lease,
        &receipt
    ));
    assert!(runtime_activity_update_settled(
        Paused,
        Some(true),
        &lease,
        &receipt
    ));
    assert!(!runtime_activity_update_settled(
        Active,
        Some(false),
        &lease,
        &receipt
    ));
    assert!(!runtime_activity_update_settled(
        Failed,
        Some(true),
        &lease,
        &receipt
    ));
}
