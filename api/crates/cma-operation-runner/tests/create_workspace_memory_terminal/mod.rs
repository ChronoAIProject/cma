use cma_operation_runner::fenced_timeout::{
    create_workspace_memory_terminal::*, create_workspace_publication::WorkspacePublicationFields,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};

fn lease(kind: MajorOpKind) -> ActiveOpLease {
    ActiveOpLease::successor(
        None,
        "workspace:w:create".into(),
        kind,
        "member".into(),
        1000,
    )
    .unwrap()
}

#[test]
fn memory_rollback_fences_at_equality_only_once() {
    let mut lease = lease(MajorOpKind::CreateWorkspace);
    let deadline = lease.deadline_at_ms;
    assert_eq!(memory_workspace_expiry_fence(&lease, deadline - 1), None);
    assert_eq!(
        memory_workspace_expiry_fence(&lease, deadline),
        Some(OpExecPhase::FencingRollback)
    );
    assert_eq!(
        memory_workspace_expiry_fence(&lease, deadline + 1),
        Some(OpExecPhase::FencingRollback)
    );
    lease.phase = OpExecPhase::FencingRollback;
    assert_eq!(memory_workspace_expiry_fence(&lease, deadline + 1), None);
}

#[test]
fn memory_ready_and_discard_keep_exact_custody() {
    let mut lease = lease(MajorOpKind::CreateWorkspace);
    let fields = WorkspacePublicationFields {
        id: "workspace",
        sandbox: "sandbox",
        owner: "owner",
        name: "project",
        path: "path",
        revision: 7,
    };
    let ready = |candidate, resolved| MemoryCreateWorkspaceEffect::Ready {
        candidate,
        source: 11u64,
        resolved,
    };
    let deadline = lease.deadline_at_ms;
    assert!(matches!(
        memory_create_workspace_publication::<_, _, u64>(
            fields,
            &lease,
            deadline - 1,
            ready(fields, Some(13))
        ),
        MemoryCreateWorkspacePublication::Ready {
            source: 11,
            resolved: 13
        }
    ));
    assert!(matches!(
        memory_create_workspace_publication::<_, _, u64>(
            fields,
            &lease,
            deadline,
            ready(fields, Some(13))
        ),
        MemoryCreateWorkspacePublication::Conflict
    ));
    for candidate in [
        WorkspacePublicationFields {
            id: "other",
            ..fields
        },
        WorkspacePublicationFields {
            sandbox: "other",
            ..fields
        },
        WorkspacePublicationFields {
            owner: "other",
            ..fields
        },
        WorkspacePublicationFields {
            name: "other",
            ..fields
        },
        WorkspacePublicationFields {
            path: "other",
            ..fields
        },
        WorkspacePublicationFields {
            revision: 8,
            ..fields
        },
    ] {
        assert!(matches!(
            memory_create_workspace_publication::<_, _, u64>(
                fields,
                &lease,
                deadline - 1,
                ready(candidate, Some(13))
            ),
            MemoryCreateWorkspacePublication::Conflict
        ));
    }
    assert!(matches!(
        memory_create_workspace_publication::<_, _, u64>(
            fields,
            &lease,
            deadline - 1,
            ready(fields, None)
        ),
        MemoryCreateWorkspacePublication::Conflict
    ));
    lease.phase = OpExecPhase::FencingRollback;
    assert!(matches!(
        memory_create_workspace_publication::<_, _, u64>(
            fields,
            &lease,
            deadline - 1,
            ready(fields, Some(13))
        ),
        MemoryCreateWorkspacePublication::Conflict
    ));
    let discarded = memory_create_workspace_publication::<u64, u64, _>(
        fields,
        &lease,
        deadline + 1,
        MemoryCreateWorkspaceEffect::Discard { failure: 19 },
    );
    assert!(
        matches!(discarded,MemoryCreateWorkspacePublication::Discard {failure:19,operation,fence} if operation==lease.op_id && fence==lease.op_fence)
    );
    lease.op_kind = MajorOpKind::RemoveWorkspace;
    assert!(matches!(
        memory_create_workspace_publication::<u64, u64, _>(
            fields,
            &lease,
            deadline + 1,
            MemoryCreateWorkspaceEffect::Discard { failure: 19 }
        ),
        MemoryCreateWorkspacePublication::Conflict
    ));
}
