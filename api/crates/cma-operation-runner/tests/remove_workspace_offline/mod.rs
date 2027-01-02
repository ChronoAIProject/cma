use cma_operation_runner::fenced_timeout::remove_workspace_offline::*;

#[test]
fn directory_segment_keeps_only_one_safe_component() {
    for allowed in ["workspace-7", "三", "a.b", "..."] {
        assert!(removal_directory_segment(allowed));
    }
    for denied in ["", ".", "..", "agent/child", "a\u{009f}b", "\n"] {
        assert!(!removal_directory_segment(denied));
    }
}

#[test]
fn directory_root_binds_the_validated_name() {
    assert!(removal_directory_root(
        "/home/cma/",
        "project",
        true,
        "/home/cma/project"
    ));
    assert!(!removal_directory_root(
        "/home/cma/",
        "project",
        false,
        "/home/cma/project"
    ));
    assert!(!removal_directory_root(
        "/home/cma/",
        "project",
        true,
        "/home/cma/other"
    ));
}

#[test]
fn worktree_path_binds_the_root_and_exact_name() {
    let root = "/home/cma/project";
    let name = "wt-01";
    let path = "/home/cma/project/.worktrees/wt-01";
    assert!(removal_directory_worktree(root, name, Some(1), path));
    assert!(!removal_directory_worktree(root, name, Some(0), path));
    assert!(!removal_directory_worktree(root, name, None, path));
    assert!(!removal_directory_worktree(
        root,
        name,
        Some(1),
        "/home/cma/project/.worktrees/wt-1"
    ));
}

#[test]
fn home_identity_preserves_missing_corrupt_and_exact() {
    assert_eq!(
        removal_home_identity::<&str, &str>(None),
        Err(RemovalHomeError::NotReady)
    );
    assert_eq!(
        removal_home_identity::<&str, _>(Some(Err("decode"))),
        Err(RemovalHomeError::Corrupt("decode"))
    );
    assert_eq!(
        removal_home_identity::<_, &str>(Some(Ok("identity"))),
        Ok("identity")
    );
}
