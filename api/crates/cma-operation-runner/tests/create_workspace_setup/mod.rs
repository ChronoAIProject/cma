use cma_operation_runner::fenced_timeout::create_workspace_setup::*;
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    status::WorkspaceStatus,
};

const COMMIT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SOURCE: InitializeSource<'static> = InitializeSource::Snapshot {
    url: "repo",
    reference: Some("branch"),
    recorded_commit: Some(COMMIT),
};
const INVALID: InitializeSource<'static> = InitializeSource::Snapshot {
    url: "repo",
    reference: Some("branch"),
    recorded_commit: Some("wrong"),
};
const LOCATION: InitializeProfileLocation<'static> = InitializeProfileLocation::Snapshot {
    connection: Some("connection"),
};
const EXECUTION: InitializeExecution = InitializeExecution {
    clone_depth: 7,
    command_seconds: 10,
    total_seconds: 300,
};

#[test]
fn initialize_request_preserves_admission_source_and_fence_order() {
    let lease = ActiveOpLease::successor(
        None,
        "workspace:sample:create".into(),
        MajorOpKind::CreateWorkspace,
        "member".into(),
        1000,
    )
    .unwrap();
    let successor = lease.reacquire_expired(lease.lease_until_ms).unwrap();
    let plan = |status, source, execution, provenance| {
        initialize_request_plan::<u64, u64>(
            status,
            &successor,
            "workspace",
            "project",
            source,
            LOCATION,
            execution,
            provenance,
        )
    };
    assert!(matches!(
        plan(
            WorkspaceStatus::Ready,
            INVALID,
            None,
            InitializeProvenance::Read(Err(9))
        ),
        InitializeRequestAction::Conflict
    ));
    assert!(matches!(
        plan(
            WorkspaceStatus::Preparing,
            INVALID,
            None,
            InitializeProvenance::Unread
        ),
        InitializeRequestAction::ResolveProvenance
    ));
    assert!(matches!(
        plan(
            WorkspaceStatus::Preparing,
            INVALID,
            None,
            InitializeProvenance::Read(Err(9))
        ),
        InitializeRequestAction::ProvenanceRefused(9)
    ));
    assert!(matches!(
        plan(
            WorkspaceStatus::Preparing,
            INVALID,
            None,
            InitializeProvenance::Read(Ok(11))
        ),
        InitializeRequestAction::InvalidSourceCommit
    ));
    assert!(matches!(
        plan(
            WorkspaceStatus::Preparing,
            SOURCE,
            None,
            InitializeProvenance::Read(Ok(11))
        ),
        InitializeRequestAction::MissingExecution
    ));
    let InitializeRequestAction::Build(plan) = plan(
        WorkspaceStatus::Preparing,
        SOURCE,
        Some(EXECUTION),
        InitializeProvenance::Read(Ok(11)),
    ) else {
        panic!("expected request");
    };
    assert!(matches!(
        plan.source,
        InitializeSourcePlan::Snapshot {
            url: "repo",
            reference: Some(COMMIT)
        }
    ));
    assert_eq!(
        (
            plan.workspace,
            plan.name,
            plan.clone_depth,
            plan.connection,
            plan.command_seconds,
            plan.total_seconds
        ),
        ("workspace", "project", 7, Some("connection"), 10, 180)
    );
    assert_eq!(
        (
            plan.operation,
            plan.origin_fence,
            plan.write_fence,
            plan.action,
            plan.provenance
        ),
        ("workspace:sample:create", 1, 2, "initialize-workspace", 11)
    );
}

#[test]
fn initialization_commands_keep_preparation_before_credentials() {
    assert_eq!(
        initialize_commands(
            vec!["prep".into(), "repeat".into()],
            vec!["repeat".into(), "credential".into()]
        ),
        vec!["prep", "repeat", "repeat", "credential"]
    );
}

#[test]
fn resolved_commit_normalizes_only_valid_hex() {
    assert_eq!(
        workspace_resolved_commit("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
        Some(vec![b'a'; 40])
    );
    assert_eq!(
        workspace_resolved_commit(&"F0".repeat(32)),
        Some("f0".repeat(32).into_bytes())
    );
    assert_eq!(workspace_resolved_commit("wrong"), None);
    assert_eq!(workspace_resolved_commit(&"a".repeat(39)), None);
    assert_eq!(workspace_resolved_commit(&"g".repeat(40)), None);
}

#[test]
fn initialized_commit_changes_only_selected_source_fields() {
    let snapshot = initialized_commit_plan(
        InitializeStoredSource::Snapshot,
        COMMIT,
        Some("exact-source"),
    )
    .unwrap();
    assert_eq!(snapshot.resolved, COMMIT.as_bytes());
    assert!(matches!(
        snapshot.source,
        InitializeSourceWrite::Replace(Some("exact-source"))
    ));
    assert!(matches!(
        initialized_commit_plan(InitializeStoredSource::PublicSnapshot, COMMIT, None::<u64>)
            .unwrap()
            .source,
        InitializeSourceWrite::Replace(None)
    ));
    assert!(matches!(
        initialized_commit_plan(InitializeStoredSource::Other, COMMIT, Some(9))
            .unwrap()
            .source,
        InitializeSourceWrite::Keep
    ));
    assert!(initialized_commit_plan(InitializeStoredSource::Snapshot, "wrong", Some(9)).is_none());
}

#[test]
fn owner_expiry_keeps_distinct_reply_error() {
    assert_eq!(initialization_owner_reply(Some(Ok(7)), 9), Ok(7));
    assert_eq!(
        initialization_owner_reply::<u64, u64>(Some(Err(8)), 9),
        Err(8)
    );
    assert_eq!(initialization_owner_reply::<u64, u64>(None, 9), Err(9));
}

#[test]
fn outer_timeout_keeps_the_original_error() {
    assert_eq!(initialization_timed_reply::<u64, u64>(Ok(7)), Ok(Some(7)));
    assert_eq!(initialization_timed_reply::<u64, u64>(Err(9)), Err(9));
}

#[test]
fn workspace_pod_read_keeps_both_error_layers() {
    assert_eq!(
        retained_workspace_pod_read::<u64, &str>(Ok(Ok(Some(7)))),
        Ok(Some(7))
    );
    assert_eq!(
        retained_workspace_pod_read::<u64, &str>(Ok(Ok(None))),
        Ok(None)
    );
    assert_eq!(
        retained_workspace_pod_read::<u64, &str>(Ok(Err("provider failed"))),
        Err("provider failed")
    );
    assert_eq!(
        retained_workspace_pod_read::<u64, &str>(Err("timed out")),
        Err("timed out")
    );
}
