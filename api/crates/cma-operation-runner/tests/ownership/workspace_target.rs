use cma_operation_runner::{
    workspace::target::{memory_workspace_pin_allowed, workspace_runtime_pin, WorkspaceRuntimePin},
    writer::PublicationTarget,
};
use cma_sandbox_domain::lease::OpExecPhase::{Executing, FencingRollback};

#[test]
fn runtime_pin_requires_the_exact_positive_generation_and_nonempty_boot() {
    assert_eq!(
        workspace_runtime_pin(Some(7), 7, Some("boot")),
        Some(WorkspaceRuntimePin {
            generation: 7,
            boot: "boot",
        })
    );
    assert_eq!(workspace_runtime_pin(Some(0), 0, Some("boot")), None);
    assert_eq!(workspace_runtime_pin(Some(6), 7, Some("boot")), None);
    assert_eq!(workspace_runtime_pin(None, 7, Some("boot")), None);
    assert_eq!(workspace_runtime_pin(Some(7), 7, Some("")), None);
    assert_eq!(workspace_runtime_pin(Some(7), 7, None), None);
}

#[test]
fn pin_refuses_deadline_equality_and_all_changed_recovery_targets() {
    let target = || PublicationTarget {
        runtime: "runtime",
        generation: 7,
        boot: "boot",
        home: "home",
    };
    assert!(memory_workspace_pin_allowed(
        None,
        target(),
        Executing,
        99,
        100
    ));
    assert!(!memory_workspace_pin_allowed(
        None,
        target(),
        Executing,
        100,
        100
    ));
    assert!(!memory_workspace_pin_allowed(
        None,
        target(),
        FencingRollback,
        99,
        100
    ));
    assert!(memory_workspace_pin_allowed(
        Some(target()),
        target(),
        FencingRollback,
        100,
        100
    ));
    for changed in [
        PublicationTarget {
            runtime: "other",
            ..target()
        },
        PublicationTarget {
            generation: 6,
            ..target()
        },
        PublicationTarget {
            boot: "other",
            ..target()
        },
        PublicationTarget {
            home: "other",
            ..target()
        },
    ] {
        assert!(!memory_workspace_pin_allowed(
            Some(changed),
            target(),
            Executing,
            99,
            100
        ));
    }
}
