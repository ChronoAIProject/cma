use super::*;
use layer3_adapter::wire::v4::WorktreeTarget;

#[test]
fn v4_workspace_inventory_refuses_omitted_and_foreign_slot_lineage() {
    let home =
        std::env::temp_dir().join(format!("cma-workspace-inventory-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&home).unwrap();
    let config = crate::config::RuntimeConfig::for_test(home.clone());
    let active = AgentSlot::new("owned-live");
    let stopped = AgentSlot::new("owned-stopped");
    let successor = AgentSlot::new("successor");
    for (slot, workspace) in [
        (&active, "original"),
        (&stopped, "original"),
        (&successor, "replacement"),
    ] {
        SlotBinding {
            slot: slot.clone(),
            workspace: workspace.into(),
            worktree: WorktreeTarget {
                workspace: "project".into(),
                name: slot.as_str().into(),
            },
            operation: "a".repeat(64),
            resources: None,
            home_identity: None,
            home_plan_digest: None,
            home_adoption: None,
            worktree_identity: None,
            worktree_stage_attempt: 0,
            worktree_conflict_cleanup: false,
            checkout_refusal: None,
            registration: None,
            conversation: None,
            writer: None,
        }
        .write(&config)
        .unwrap();
    }
    let request = RemoveWorkspacePayload {
        rt_op_id: "b".repeat(64),
        workspace_id: "original".into(),
        name: "project".into(),
        agent_slots: vec![active.clone(), stopped.clone()],
    };
    let known = workspace_slot_bindings(&config, &request).unwrap();
    let absent = BTreeSet::new();
    assert!(verify_inventory(
        &known,
        &requested_slots(&request.agent_slots).unwrap(),
        &absent
    )
    .is_ok());
    assert!(verify_inventory(&known, &BTreeSet::from([active.clone()]), &absent).is_err());
    assert!(verify_inventory(
        &known,
        &BTreeSet::from([active.clone(), stopped.clone(), AgentSlot::new("unknown")]),
        &absent,
    )
    .is_err());
    assert!(verify_inventory(
        &known,
        &BTreeSet::from([active, stopped, successor]),
        &absent
    )
    .is_err());
    fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn prepares_only_the_empty_default_workspace_without_credentials() {
    use crate::supervisor::indexed_tests::fixture::{
        commands, fenced_v4, receipt, retained_config, submit, workspace_plan,
    };
    use crate::writer_fence::SupervisorBoundary;
    use layer3_adapter::wire::v4::{
        BootstrapPreparedRuntimePayload, BootstrapPreparedRuntimeResponse,
        InitializeWorkspaceResponse, BOOTSTRAP_PREPARED_RUNTIME_PATH, INITIALIZE_WORKSPACE_PATH,
    };

    let root = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("cma-prepared-workspace-{}", uuid::Uuid::new_v4()));
    let config = retained_config(&root);
    let supervisor = Supervisor::start(config.clone(), SupervisorBoundary::default())
        .await
        .unwrap();
    let install = fenced_v4(
        &supervisor,
        1,
        1,
        None,
        BootstrapPreparedRuntimePayload {
            rt_op_id: "a".repeat(64),
            install: commands(),
        },
    );
    let _: BootstrapPreparedRuntimeResponse =
        receipt(submit(&supervisor, BOOTSTRAP_PREPARED_RUNTIME_PATH, &install).await);

    let mut setup = commands();
    setup.commands.push("printf rejected > must-not-run".into());
    let refused = fenced_v4(
        &supervisor,
        2,
        2,
        None,
        InitializeWorkspacePayload {
            rt_op_id: "b".repeat(64),
            workspace: workspace_plan("prepared", "workspace"),
            setup,
        },
    );
    let (status, body) = submit(&supervisor, INITIALIZE_WORKSPACE_PATH, &refused).await;
    assert_eq!(status, axum::http::StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "credential_not_installed");
    assert!(!config.home.join("workspace").exists());

    let admitted = fenced_v4(
        &supervisor,
        3,
        3,
        None,
        InitializeWorkspacePayload {
            rt_op_id: "c".repeat(64),
            workspace: workspace_plan("prepared", "workspace"),
            setup: commands(),
        },
    );
    let published: InitializeWorkspaceResponse =
        receipt(submit(&supervisor, INITIALIZE_WORKSPACE_PATH, &admitted).await);
    assert_eq!(published.receipt.workspace.workspace_id, "prepared");
    assert!(published.receipt.setup_commands.is_empty());
    assert!(config.home.join("workspace/.git").is_dir());
    drop(supervisor);
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn supervisor_reclaims_isolated_runtime_state_scratch() {
    use crate::supervisor::indexed_tests::fixture::retained_config;
    use crate::workspace_journal::SharedMove;
    use crate::writer_fence::SupervisorBoundary;

    let root = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("cma-state-sweeper-{}", uuid::Uuid::new_v4()));
    let config = retained_config(&root);
    let supervisor = Supervisor::prepare_supervisor(config.clone(), SupervisorBoundary::default())
        .await
        .unwrap();
    let scratch = config.state_root.join("skill-scratch");
    fs::create_dir(&scratch).unwrap();
    fs::write(scratch.join("old"), b"isolated").unwrap();
    let operation = "a".repeat(64);
    let owned = trash::OwnedPath::capture(&config.state_root, &scratch).unwrap();
    trash::atomic_move_to_trash(&config.state_root, &owned, &operation).unwrap();
    let moved = SharedMove {
        relative: "skill-scratch".into(),
        workspace: None,
        operation,
        identity: owned.identity(),
    }
    .ready(&config.state_root.join(".trash"))
    .unwrap();
    assert!(moved.exists());
    fs::create_dir(&scratch).unwrap();
    fs::write(scratch.join("successor"), b"retained").unwrap();

    supervisor.start_workspace_sweeper();
    tokio::time::timeout(Duration::from_secs(5), async {
        while moved.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(fs::read(scratch.join("successor")).unwrap(), b"retained");
    drop(supervisor);
    fs::remove_dir_all(root).unwrap();
}
