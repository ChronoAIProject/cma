use cma_operation_runner::workspace::displacement::{
    workspace_displacement, WorkspaceDisplacement, WorkspaceRuntimePin,
};

#[test]
fn displaced_create_uses_only_the_exact_old_runtime() {
    let pin = WorkspaceRuntimePin {
        sandbox_id: "sandbox",
        runtime_id: "runtime",
        generation: 4,
        boot_id: "first",
        home_identity: "home",
    };
    let successor = WorkspaceRuntimePin {
        generation: 5,
        boot_id: "second",
        ..pin
    };
    assert_eq!(
        workspace_displacement(None, Some(successor), None),
        WorkspaceDisplacement::Continue
    );
    assert_eq!(
        workspace_displacement(Some(pin), Some(pin), None),
        WorkspaceDisplacement::Continue
    );
    assert_eq!(
        workspace_displacement(Some(pin), Some(successor), None),
        WorkspaceDisplacement::WaitForStop
    );
    assert_eq!(
        workspace_displacement(Some(pin), None, None),
        WorkspaceDisplacement::WaitForStop
    );
    for foreign in [
        WorkspaceRuntimePin {
            sandbox_id: "foreign",
            ..pin
        },
        WorkspaceRuntimePin {
            runtime_id: "foreign",
            ..pin
        },
        WorkspaceRuntimePin {
            generation: 5,
            ..pin
        },
        WorkspaceRuntimePin {
            boot_id: "foreign",
            ..pin
        },
        WorkspaceRuntimePin {
            home_identity: "foreign",
            ..pin
        },
    ] {
        assert_eq!(
            workspace_displacement(Some(pin), Some(foreign), None),
            WorkspaceDisplacement::WaitForStop
        );
        assert_eq!(
            workspace_displacement(Some(pin), Some(successor), Some(foreign)),
            WorkspaceDisplacement::WaitForStop
        );
    }
    assert_eq!(
        workspace_displacement(Some(pin), Some(pin), Some(pin)),
        WorkspaceDisplacement::Continue
    );
    for current in [None, Some(successor)] {
        assert_eq!(
            workspace_displacement(Some(pin), current, Some(pin)),
            WorkspaceDisplacement::SettleInterrupted
        );
    }
}

#[test]
fn only_missing_stop_for_a_pinned_runtime_loss_resume_defers() {
    use cma_operation_runner::workspace::displacement::resume_needs_workspace_stop;
    assert!(resume_needs_workspace_stop(true, true, false, true));
    assert!(!resume_needs_workspace_stop(true, true, true, true));
    assert!(!resume_needs_workspace_stop(true, true, false, false));
    assert!(!resume_needs_workspace_stop(false, true, false, true));
    assert!(!resume_needs_workspace_stop(true, false, false, true));
}

#[test]
fn interruption_requires_the_exact_receipt_and_aggregate() {
    use cma_operation_runner::workspace::displacement::interruption_readback;
    assert!(interruption_readback(true, true));
    assert!(!interruption_readback(false, true));
    assert!(!interruption_readback(true, false));
    assert!(!interruption_readback(false, false));
}
