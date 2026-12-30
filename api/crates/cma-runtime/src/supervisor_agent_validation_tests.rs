use super::*;
use cma_runtime_wire::wire::v4::PreparedAgentResources;

#[tokio::test]
async fn worktree_reverse_link_recovers_after_move_and_preserves_existing_stage() {
    let fixture = Supervisor::slot_fixture().await;
    let config = &fixture.supervisor.config;
    let plan = fixture.open(1, 'a', "1").request;
    let worktree = plan.resources.worktree;
    let operation = plan.rt_op_id;
    let target = crate::worktree::expected_path(&config.home, &worktree.workspace, &worktree.name);
    let stage = super::super::agent::receipts::worktree_stage(&config.home, &operation).unwrap();
    let tree = crate::worktree::stage_resource(
        &config.home,
        config.allow_local_git,
        &worktree,
        "HEAD",
        &operation,
        stage.clone(),
    )
    .await
    .unwrap();
    inspect_staged_worktree(config, &worktree, &stage, &operation, &tree.base_commit)
        .await
        .unwrap()
        .unwrap();
    let registration = slot_registration(&config.home, &worktree, &stage, &operation)
        .unwrap()
        .unwrap();
    let identity = DirectoryIdentity::inspect(&config.home, &registration)
        .unwrap()
        .unwrap();
    let slot = plan.resources.agent_id;
    let binding = SlotBinding {
        slot: slot.clone(),
        workspace: fixture.provenance(1).workspace_id.unwrap(),
        worktree,
        operation,
        resources: Some(PreparedAgentResources {
            agent_id: slot.clone(),
            worktree_path: target.to_str().unwrap().into(),
            branch: tree.branch,
            base_commit: tree.base_commit,
            home: config.agent_home(slot.as_str()).to_str().unwrap().into(),
        }),
        home_identity: None,
        home_plan_digest: None,
        home_adoption: None,
        worktree_identity: DirectoryIdentity::inspect(&config.home, &stage).unwrap(),
        worktree_stage_attempt: 0,
        worktree_conflict_cleanup: false,
        checkout_refusal: None,
        registration: Some((registration.clone(), identity)),
        conversation: None,
        writer: None,
    };
    let repository = config.home.join(&binding.worktree.workspace);
    crate::git::GitRunner::new(config.allow_local_git)
        .checked(
            &repository,
            ["pack-refs", "--all", "--prune"],
            "pack slot ref",
        )
        .await
        .unwrap();
    let branch = &binding.resources.as_ref().unwrap().branch;
    assert!(!repository.join(".git/refs/heads").join(branch).exists());
    let directory = std::fs::File::open(&registration).unwrap();
    super::super::agent::verify_worktree_publication(
        config,
        &binding,
        &stage,
        &directory,
        &registration,
    )
    .unwrap();
    std::fs::rename(&stage, &target).unwrap();
    let foreign = config.home.join("retained-fixture");
    std::fs::write(&foreign, b"preserved").unwrap();
    let abandoned = registration.join("gitdir.cma-stage");
    std::fs::hard_link(&foreign, &abandoned).unwrap();
    use crate::agent_attachment::{held_staging_probe, staging_name, staging_names};
    let (_probe_guard, probe) = held_staging_probe();
    for attempt in probe.filter(|attempt| *attempt != 0) {
        std::fs::write(
            registration.join(staging_name("gitdir.cma-stage", attempt)),
            b"retained",
        )
        .unwrap();
    }
    let error = publish_worktree(config, &binding, &target).unwrap_err();
    assert!(error.retryable);
    assert_eq!(
        std::fs::read_to_string(registration.join("gitdir"))
            .unwrap()
            .trim_end(),
        stage.join(".git").to_str().unwrap()
    );
    for caller in 0..129 {
        let name = staging_names(format!("unrelated-stage-{caller}"))
            .next()
            .unwrap();
        crate::agent_attachment::open_at(
            &directory,
            &name,
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
            0o600,
        )
        .unwrap();
    }
    binding
        .worktree_identity
        .unwrap()
        .require(&config.home, &target)
        .unwrap();
    for _ in 0..2 {
        publish_worktree(config, &binding, &target).unwrap();
        assert_eq!(
            std::fs::read_to_string(registration.join("gitdir"))
                .unwrap()
                .trim_end(),
            target.join(".git").to_str().unwrap()
        );
        assert_eq!(std::fs::read(&foreign).unwrap(), b"preserved");
        assert_eq!(std::fs::read(&abandoned).unwrap(), b"preserved");
    }
}
