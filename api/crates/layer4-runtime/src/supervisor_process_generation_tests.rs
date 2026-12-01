use super::*;

#[tokio::test]
async fn lower_runtime_generation_cannot_mutate_after_home_authority_advances() {
    let fixture = Fixture::new();
    let supervisor = fixture.start().await;
    bootstrap_home(&supervisor, Vec::new()).await;

    let mut successor = fixture.config.clone();
    successor.generation += 1;
    crate::persistent_home::initialize(&successor).unwrap();
    crate::persistent_home::verify(&successor).unwrap();

    for refused in [
        initialize(&supervisor, 2).await,
        rotate(&supervisor, 2).await,
    ] {
        assert_ne!(refused.0, axum::http::StatusCode::OK);
        assert_eq!(refused.1["code"], "persistent_home_invalid");
    }
    assert!(!fixture.config.home.join("project").exists());
    assert!(Supervisor::new(fixture.config.clone(), SupervisorBoundary::default()).is_err());
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn post_start_ledger_corruption_fences_v4_mutations() {
    use layer3_adapter::wire::v4::*;
    use layer3_adapter::wire::FencedRequest;

    let fixture = Supervisor::slot_fixture().await;
    let config = &fixture.supervisor.config;
    let barrier = config
        .state_root
        .join("runtime-mutations")
        .join(crate::ledger_format::BARRIER);
    assert!(barrier.is_file());
    std::fs::write(&barrier, b"{broken").unwrap();

    let workspace = WorkspacePlan {
        workspace_id: "workspace-blocked".into(),
        name: "must-not-prepare".into(),
        source: layer3_adapter::WorkspaceSource::Init,
        clone_depth: 1,
        repository_connection_id: None,
    };
    let install = CommandPlan {
        commands: vec!["touch must-not-install".into()],
        timeout_seconds: 5,
        total_timeout_seconds: 5,
        output_limit_bytes: 4096,
    };
    let mut provenance = fixture.provenance(1);
    provenance.workspace_id = None;
    let bootstrap = FencedRequest::new_v4(
        1,
        BootstrapRuntimePayload {
            rt_op_id: "a".repeat(64),
            credential: CredentialPlan {
                value: layer3_adapter::RuntimeCredential::new("fixture"),
                custody_generation: Some(1),
                github_route: None,
            },
            install: install.clone(),
            default_workspace: workspace.clone(),
        },
        provenance.clone(),
    );
    let initialize = FencedRequest::new_v4(
        1,
        InitializeWorkspacePayload {
            rt_op_id: "b".repeat(64),
            workspace,
            setup: CommandPlan {
                commands: vec![],
                ..install
            },
        },
        provenance,
    );
    let open = fixture.open(1, 'c', "1");
    for response in [
        fixture.post(BOOTSTRAP_RUNTIME_PATH, &bootstrap).await,
        fixture.post(INITIALIZE_WORKSPACE_PATH, &initialize).await,
        fixture.post(OPEN_AGENT_COMPLETE_PATH, &open).await,
    ] {
        assert!(!response.status().is_success());
        let failure: serde_json::Value = response.json().await.unwrap();
        assert_eq!(failure["code"], "mutation_ledger_format_hold");
    }
    assert_eq!(std::fs::read(barrier).unwrap(), b"{broken");
    assert!(!config.home.join("must-not-install").exists());
    assert!(!config.home.join("must-not-prepare").exists());
    assert!(!config
        .agent_home(open.request.resources.agent_id.as_str())
        .exists());
    assert!(!config.home.join("project/.worktrees/agent-1").exists());
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn open_retries_from_claimed_partial_resources_and_preserves_namesakes() {
    use crate::supervisor::agent::receipts::{
        slot_registration, worktree_stage, DirectoryIdentity, HomeAdoption, SlotBinding,
    };
    use layer3_adapter::wire::v4::{
        OpenAgentCompleteResponse, PreparedAgentResources, OPEN_AGENT_COMPLETE_PATH,
    };

    let fixture = Supervisor::slot_fixture().await;
    let config = &fixture.supervisor.config;
    let request = fixture.open(1, 'a', "1");
    let operation = &request.request.rt_op_id;
    let plan = &request.request.resources;
    let worktree = &plan.worktree;
    let stage = worktree_stage(&config.home, operation).unwrap();
    std::fs::create_dir_all(&stage).unwrap();
    let git_stage = crate::worktree::stage_resource(
        &config.home,
        config.allow_local_git,
        worktree,
        &plan.base,
        operation,
        stage.clone(),
    )
    .await
    .unwrap();
    let registration = slot_registration(&config.home, worktree, &stage, operation)
        .unwrap()
        .unwrap();
    std::fs::remove_file(stage.join(".git")).unwrap();
    let other_registration = registration.with_extension("unrelated");
    std::fs::create_dir(&other_registration).unwrap();
    std::fs::write(
        other_registration.join("gitdir"),
        stage.join(".git").as_os_str().as_encoded_bytes(),
    )
    .unwrap();
    std::fs::write(other_registration.join("locked"), b"another-operation").unwrap();
    let namesake = stage.with_extension("1");
    std::fs::create_dir(&namesake).unwrap();
    std::fs::write(namesake.join("unrelated"), b"preserved").unwrap();
    let home_plan = crate::supervisor::agent_resources::slot_home_plan(operation, plan.clone());
    let home_stage = crate::agent_home::staging_path(config, plan.agent_id.as_str(), operation);
    std::fs::create_dir_all(&home_stage).unwrap();
    std::fs::write(home_stage.join("partial-home"), b"interrupted").unwrap();
    let home_namesake =
        crate::agent_home::adoption_stage_path(config, plan.agent_id.as_str(), operation, 1);
    std::fs::create_dir(&home_namesake).unwrap();
    std::fs::write(home_namesake.join("unrelated"), b"preserved").unwrap();
    let resolved = PreparedAgentResources {
        agent_id: plan.agent_id.clone(),
        worktree_path: crate::worktree::expected_path(
            &config.home,
            &worktree.workspace,
            &worktree.name,
        )
        .to_str()
        .unwrap()
        .into(),
        branch: crate::worktree::slot_branch(&worktree.name, operation),
        base_commit: git_stage.base_commit,
        home: config
            .agent_home(plan.agent_id.as_str())
            .to_str()
            .unwrap()
            .into(),
    };
    SlotBinding {
        slot: plan.agent_id.clone(),
        workspace: fixture.provenance(1).workspace_id.unwrap(),
        worktree: worktree.clone(),
        operation: operation.clone(),
        resources: Some(resolved.clone()),
        home_identity: None,
        home_plan_digest: None,
        home_adoption: Some(HomeAdoption {
            operation: operation.clone(),
            replacement: DirectoryIdentity::inspect(&home_stage).unwrap().unwrap(),
            plan_digest: home_plan.request_sha256,
            populated: false,
            stage_attempt: 0,
        }),
        worktree_identity: DirectoryIdentity::inspect(&stage).unwrap(),
        worktree_stage_attempt: 0,
        registration: None,
        conversation: None,
        writer: None,
    }
    .write(config)
    .unwrap();
    let failed = fixture.post(OPEN_AGENT_COMPLETE_PATH, &request).await;
    assert!(!failed.status().is_success());
    assert_eq!(
        failed.json::<serde_json::Value>().await.unwrap()["code"],
        "agent_worktree_stage_isolated"
    );
    assert!(!stage.exists());
    assert!(!registration.exists());
    assert_eq!(
        std::fs::read(other_registration.join("locked")).unwrap(),
        b"another-operation"
    );
    assert!(!std::path::Path::new(&resolved.worktree_path).exists());

    let opened = fixture
        .post(OPEN_AGENT_COMPLETE_PATH, &request)
        .await
        .error_for_status()
        .unwrap()
        .json::<OpenAgentCompleteResponse>()
        .await
        .unwrap();
    assert_eq!(opened.receipt.resources, resolved);
    assert_eq!(opened.receipt.rt_op_id, *operation);
    assert_eq!(
        std::fs::read(namesake.join("unrelated")).unwrap(),
        b"preserved"
    );
    assert!(!std::path::Path::new(&resolved.home)
        .join("partial-home")
        .exists());
    assert_eq!(
        std::fs::read(home_namesake.join("unrelated")).unwrap(),
        b"preserved"
    );
    fixture.stop(2).await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn v4_slot_open_reply_loss_reuses_conversation_and_pid() {
    use layer3_adapter::wire::v4::OPEN_AGENT_COMPLETE_PATH;
    const SLOT: &str = "agent-1";

    let fixture = Supervisor::slot_fixture().await;
    let request = fixture.open(1, 'a', "1");
    let response = fixture.post(OPEN_AGENT_COMPLETE_PATH, &request).await;
    assert!(response.status().is_success());
    drop(response);
    let home = fixture.supervisor.config.agent_home(SLOT);
    let process = std::fs::read(home.join("process")).unwrap();
    let replay = fixture.opened().await;
    assert_eq!(replay.authority_fence, 1);
    assert_eq!(replay.receipt.rt_op_id, request.request.rt_op_id);
    assert_eq!(
        replay.receipt.conversation_id,
        layer3_adapter::ConversationId::new("conversation-1")
    );
    assert_eq!(std::fs::read(home.join("process")).unwrap(), process);
    assert_eq!(
        std::fs::read(home.join("conversation-effects")).unwrap(),
        b"created\n"
    );
    fixture.stop(2).await;
}
