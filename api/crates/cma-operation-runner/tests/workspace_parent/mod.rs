#[test]
fn parent_witness_checks_every_runtime_field() {
    use cma_operation_runner::workspace::parent::{
        workspace_parent_witness, WorkspaceParentComparison::*, WorkspaceParentWitness,
        WorkspaceRuntimeWitness,
    };
    use cma_sandbox_domain::status::SandboxStatus;

    let runtime = WorkspaceRuntimeWitness {
        boot_id: Some("boot"),
        runtime_id: "runtime",
        runtime_version: "v1",
        provision_generation: Some(7),
        bound_at: "binding-time",
    };
    let original = WorkspaceParentWitness {
        sandbox_id: "sandbox",
        owner: "owner",
        status: SandboxStatus::Active,
        runtime: Some(runtime),
        credential_generation: 11,
        runtime_high_water: 7,
    };
    let missing = WorkspaceParentWitness {
        runtime: None,
        ..original
    };
    assert_eq!(workspace_parent_witness(original, original), CheckOperation);
    assert_eq!(workspace_parent_witness(missing, missing), CheckOperation);
    assert_eq!(workspace_parent_witness(missing, original), Changed);
    assert_eq!(
        workspace_parent_witness(
            original,
            WorkspaceParentWitness {
                sandbox_id: "foreign",
                owner: "changed",
                ..original
            }
        ),
        Unrelated,
    );
    for observed in [
        missing,
        WorkspaceParentWitness {
            owner: "changed",
            ..original
        },
        WorkspaceParentWitness {
            status: SandboxStatus::Paused,
            ..original
        },
        WorkspaceParentWitness {
            credential_generation: 12,
            ..original
        },
        WorkspaceParentWitness {
            runtime_high_water: 8,
            ..original
        },
    ] {
        assert_eq!(workspace_parent_witness(original, observed), Changed);
    }
    for observed in [
        WorkspaceRuntimeWitness {
            boot_id: None,
            ..runtime
        },
        WorkspaceRuntimeWitness {
            boot_id: Some("other-boot"),
            ..runtime
        },
        WorkspaceRuntimeWitness {
            runtime_id: "other-runtime",
            ..runtime
        },
        WorkspaceRuntimeWitness {
            runtime_version: "v2",
            ..runtime
        },
        WorkspaceRuntimeWitness {
            provision_generation: None,
            ..runtime
        },
        WorkspaceRuntimeWitness {
            provision_generation: Some(8),
            ..runtime
        },
        WorkspaceRuntimeWitness {
            bound_at: "other-time",
            ..runtime
        },
    ] {
        let observed = WorkspaceParentWitness {
            runtime: Some(observed),
            ..original
        };
        assert_eq!(workspace_parent_witness(original, observed), Changed);
    }
}
