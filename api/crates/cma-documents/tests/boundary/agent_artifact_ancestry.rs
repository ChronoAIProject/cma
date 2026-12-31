use cma_documents::agent_artifact_ancestry::complete_artifact_ancestry;

#[test]
fn artifact_binding_requires_the_original_ancestry() {
    assert_eq!(
        complete_artifact_ancestry(Some("agent"), Some("workspace"), Some("worktree")),
        Some(("agent", "workspace", "worktree"))
    );
    for (agent, workspace, worktree) in [
        (None, Some("workspace"), Some("worktree")),
        (Some("agent"), None, Some("worktree")),
        (Some("agent"), Some("workspace"), None),
    ] {
        assert_eq!(complete_artifact_ancestry(agent, workspace, worktree), None);
    }
}
