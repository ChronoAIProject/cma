use super::preclose::mongo::exercise_worktree_intent;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_removes_workspace_after_stopping_an_agent_with_first_worktree_debt() {
    Box::pin(exercise_worktree_intent()).await;
}
