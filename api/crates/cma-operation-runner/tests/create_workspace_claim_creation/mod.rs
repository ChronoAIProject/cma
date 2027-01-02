use cma_operation_runner::{
    fenced_timeout::create_workspace_claim_creation::*, writer::ClaimRequest,
};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    status::WorkspaceStatus,
};

#[test]
fn mongo_creation_reads_only_the_exact_allowed_incumbent() {
    let input = WorkspaceCreationProbe {
        workspace: "workspace",
        status: WorkspaceStatus::Preparing,
        resolved_commit_present: false,
        recovery_present: false,
        attempts: 0,
        staged_work_fence: 1,
        binding_present: false,
        binding_projection: None,
    };
    assert!(
        matches!(workspace_mongo_creation_read::<u64>(input,None),WorkspaceCreationRead::Start(id) if id=="workspace:workspace:create")
    );
    assert!(matches!(
        workspace_mongo_creation_read(input, Some(7)),
        WorkspaceCreationRead::Decode {
            raw: 7,
            binding_matches: None
        }
    ));
    assert!(matches!(
        workspace_mongo_creation_read(
            WorkspaceCreationProbe {
                binding_present: true,
                binding_projection: Some(true),
                ..input
            },
            Some(7)
        ),
        WorkspaceCreationRead::Decode {
            raw: 7,
            binding_matches: Some(true)
        }
    ));
    for wrong in [None, Some(false)] {
        assert!(matches!(
            workspace_mongo_creation_read(
                WorkspaceCreationProbe {
                    binding_present: true,
                    binding_projection: wrong,
                    ..input
                },
                Some(7)
            ),
            WorkspaceCreationRead::Decline
        ));
    }
    for wrong in [
        WorkspaceCreationProbe {
            binding_present: true,
            binding_projection: Some(true),
            ..input
        },
        WorkspaceCreationProbe {
            attempts: 1,
            ..input
        },
        WorkspaceCreationProbe {
            recovery_present: true,
            ..input
        },
        WorkspaceCreationProbe {
            resolved_commit_present: true,
            ..input
        },
        WorkspaceCreationProbe {
            staged_work_fence: 2,
            ..input
        },
        WorkspaceCreationProbe {
            status: WorkspaceStatus::Removing,
            ..input
        },
    ] {
        assert!(matches!(
            workspace_mongo_creation_read::<u64>(wrong, None),
            WorkspaceCreationRead::Decline
        ));
    }
}

#[test]
fn mongo_creation_preserves_corruption_and_exact_created_lease() {
    let request = || ClaimRequest {
        holder: "member".to_owned(),
        now_ms: 1000,
    };
    let first = workspace_mongo_creation::<u64>(
        WorkspaceMongoCreation::First {
            operation_id: "workspace:w:create".to_owned(),
        },
        request(),
    )
    .unwrap()
    .unwrap();
    let reference = ActiveOpLease::successor(
        None,
        "workspace:w:create".into(),
        MajorOpKind::CreateWorkspace,
        "member".into(),
        1000,
    )
    .unwrap();
    assert_eq!(first, reference);
    let corrupt = workspace_mongo_creation(
        WorkspaceMongoCreation::Incumbent {
            decoded: Err(31u64),
            binding_matches: Some(true),
            origin_key_present: false,
        },
        request(),
    );
    assert!(matches!(corrupt, Err(WorkspaceCreationFailure::Decode(31))));
    let live = workspace_mongo_creation::<u64>(
        WorkspaceMongoCreation::Incumbent {
            decoded: Ok(reference),
            binding_matches: Some(true),
            origin_key_present: false,
        },
        request(),
    );
    assert!(matches!(live, Ok(None)));
}
