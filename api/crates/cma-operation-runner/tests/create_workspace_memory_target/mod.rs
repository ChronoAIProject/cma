use cma_operation_runner::fenced_timeout::{
    create_workspace_memory_custody::MemoryWorkspaceCustodyError,
    create_workspace_memory_target::*, create_workspace_runtime::WorkspaceParentPolicy,
};
use cma_sandbox_domain::{
    status::{SandboxStatus, WorkspaceStatus},
    workspace_bootstrap::{BootstrapParent, BootstrapRuntime, BootstrapWorkspace},
};

#[test]
fn memory_receiver_requires_exact_parent_current_generation_and_home() {
    let parent = BootstrapParent {
        sandbox_id: "sandbox",
        owner: "owner",
        status: SandboxStatus::Active,
        lifecycle: None,
        profiles: &[],
        credential_delivered: true,
    };
    let child = BootstrapWorkspace {
        sandbox_id: "sandbox",
        owner: "owner",
        status: WorkspaceStatus::Preparing,
        profile_slot: None,
        profile_id: "profile",
        profile_revision: 1,
        has_work_lease: true,
        failed: false,
        removed: false,
    };
    let policy = WorkspaceParentPolicy {
        parent,
        child,
        runtime: BootstrapRuntime {
            high_water: 7,
            binding: Some((Some(7), Some("boot"))),
            home: Some((true, false)),
        },
        capturing: false,
        archive_pending: false,
    };
    let binding = |generation, boot| MemoryRuntimeBinding {
        runtime: "handle",
        generation,
        boot,
    };
    let good =
        memory_workspace_receiver(policy, Some(binding(Some(7), Some("boot"))), Some(13)).unwrap();
    assert_eq!(
        (good.runtime, good.generation, good.boot, good.home),
        ("handle", 7, "boot", 13)
    );
    assert!(memory_workspace_receiver(policy, None, Some(13)).is_none());
    for generation in [None, Some(0), Some(8)] {
        assert!(memory_workspace_receiver(
            policy,
            Some(binding(generation, Some("boot"))),
            Some(13)
        )
        .is_none());
    }
    for boot in [None, Some("")] {
        assert!(
            memory_workspace_receiver(policy, Some(binding(Some(7), boot)), Some(13)).is_none()
        );
    }
    assert!(
        memory_workspace_receiver::<u64>(policy, Some(binding(Some(7), Some("boot"))), None)
            .is_none()
    );
    assert!(memory_workspace_receiver(
        WorkspaceParentPolicy {
            capturing: true,
            ..policy
        },
        Some(binding(Some(7), Some("boot"))),
        Some(13)
    )
    .is_none());
    assert!(memory_workspace_receiver(
        WorkspaceParentPolicy {
            archive_pending: true,
            ..policy
        },
        Some(binding(Some(7), Some("boot"))),
        Some(13)
    )
    .is_none());
    assert!(memory_workspace_receiver(
        WorkspaceParentPolicy {
            child: BootstrapWorkspace {
                owner: "foreign",
                ..child
            },
            ..policy
        },
        Some(binding(Some(7), Some("boot"))),
        Some(13)
    )
    .is_none());
}

#[test]
fn memory_receiver_preserves_attachment_error_and_identity() {
    let receiver = |home| MemoryReceiver {
        runtime: "handle",
        generation: 7,
        boot: "boot",
        home,
    };
    let good = memory_workspace_receiver_identity(receiver(Some(Ok(13)))).unwrap();
    assert_eq!(
        (good.runtime, good.generation, good.boot, good.home),
        ("handle", 7, "boot", 13)
    );
    assert!(matches!(
        memory_workspace_receiver_identity::<u64, u64>(receiver(None)),
        Err(MemoryWorkspaceCustodyError::Conflict)
    ));
    assert!(matches!(
        memory_workspace_receiver_identity(receiver(Some(Err(19)))),
        Err(MemoryWorkspaceCustodyError::Observation(19))
    ));
}
