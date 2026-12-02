use super::*;

#[tokio::test]
async fn rejected_checkout_retains_git_and_allows_a_numbered_successor() {
    let fixture = SlotFixture::new().await;
    let original = fixture.open(1, 'a', "1");
    let repo = fixture.config.home.join("project");
    let branch = crate::worktree::slot_branch(SLOT, &original.request.rt_op_id);
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .current_dir(&repo)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{:?}", output);
        output.stdout
    };
    git(&["branch", &branch]);
    let commit = git(&["rev-parse", &branch]);

    for _ in 0..2 {
        let response = fixture.post(OPEN_AGENT_COMPLETE_PATH, &original).await;
        assert!(!response.status().is_success());
        let failure: serde_json::Value = response.json().await.unwrap();
        assert_eq!(
            failure["code"], "agent_worktree_checkout_retained",
            "{failure}"
        );
        assert_eq!(
            failure["detail"],
            "the staged branch has foreign or changed authority"
        );
    }
    assert!(!fixture.config.agent_home(SLOT).exists());
    assert!(fixture.supervisor.bridge(SLOT).await.is_none());

    let mut successor = fixture.open(2, 'b', "1");
    successor.request.resources.worktree.name = "replacement".into();
    let response: OpenAgentCompleteResponse = fixture
        .post(OPEN_AGENT_COMPLETE_PATH, &successor)
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(response.authority_fence, 2);
    assert_eq!(response.receipt.rt_op_id, successor.request.rt_op_id);
    assert_eq!(git(&["rev-parse", &branch]), commit);

    let response = fixture.post(OPEN_AGENT_COMPLETE_PATH, &original).await;
    assert!(!response.status().is_success());
    assert_eq!(git(&["rev-parse", &branch]), commit);
    fixture.stop(3).await;
}
