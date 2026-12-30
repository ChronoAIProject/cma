use super::*;
use cma_runtime_wire::wire::v4::WorktreeTarget;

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
    use cma_runtime_wire::wire::v4::{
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

#[cfg(target_os = "linux")]
fn fixture_root(name: &str) -> std::path::PathBuf {
    std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("cma-{name}-{}", uuid::Uuid::new_v4()))
}

#[cfg(target_os = "linux")]
async fn supervisor_with_desktop(root: &Path) -> (Arc<Supervisor>, (i32, u64)) {
    use crate::desktop_process::{
        legacy::LegacyDesktop, tests::child_with_open_output, DesktopSession,
    };
    use crate::supervisor::indexed_tests::fixture::retained_config;
    use crate::writer_fence::SupervisorBoundary;

    let boundary = SupervisorBoundary::default();
    let mut supervisor = Supervisor::prepare_supervisor(retained_config(root), boundary)
        .await
        .unwrap();
    let (desktop, _) = child_with_open_output().await;
    let desktop = DesktopSession::Legacy(Box::new(LegacyDesktop::new(desktop)));
    let identity = desktop.live_process_identity().unwrap();
    Arc::get_mut(&mut supervisor).unwrap().desktop_process = Some(desktop);
    (supervisor, identity)
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn workspace_setup_attributes_the_current_desktop_session() {
    let root = fixture_root("setup-desktop");
    let (supervisor, identity) = supervisor_with_desktop(&root).await;
    assert_eq!(
        supervisor.workspace_setup_siblings("project").await,
        [identity]
    );
    drop(supervisor);
    fs::remove_dir_all(root).unwrap();
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "run the test binary as PID 1 in a fresh Linux PID namespace with private procfs"]
async fn restarted_setup_join_accepts_only_the_registered_desktop() {
    use crate::desktop_process::tests::child_with_open_output;
    use crate::install::{join_workspace_setup_with_writers, run_workspace_setup_with_writers};

    assert_eq!(std::process::id(), 1, "test requires its own PID namespace");
    let root = fixture_root("setup-desktop-restart");
    let (supervisor, _) = supervisor_with_desktop(&root).await;
    let config = supervisor.config.clone();
    let op = "6".repeat(64);
    let cwd = config
        .home
        .join(".cma/staging")
        .join(&op)
        .join("checkout/project");
    fs::create_dir_all(&cwd).unwrap();
    let plan = cma_runtime_wire::wire::v4::CommandPlan {
        commands: vec!["touch setup-ran".into()],
        timeout_seconds: 5,
        total_timeout_seconds: 5,
        output_limit_bytes: 1024,
    };
    let siblings = || supervisor.workspace_setup_siblings("project");
    let setup = run_workspace_setup_with_writers(&config, &op, &cwd, &plan, siblings());
    assert_eq!(setup.await.unwrap().len(), 1);
    // The setup's record is gone, as after a restart, so only the registered
    // identity attributes the desktop session.
    join_workspace_setup_with_writers(&config, &op, &cwd, siblings())
        .await
        .expect("the registered desktop session is attributed");
    let (unregistered, _output) = child_with_open_output().await;
    let refused = join_workspace_setup_with_writers(&config, &op, &cwd, siblings()).await;
    drop(unregistered);
    assert_eq!(refused.unwrap_err().code, "command_writer_unconfirmed");
    drop(supervisor);
    fs::remove_dir_all(root).unwrap();
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "run the test binary as PID 1 in a fresh Linux PID namespace with private procfs"]
async fn setup_beside_an_installation_daemon_initializes_and_replays() {
    use crate::supervisor::indexed_tests::fixture::{
        commands, fenced_v4, receipt, retained_config, submit, test_credential, workspace_plan,
    };
    use crate::test_markers::wait_for_pids;
    use crate::writer_fence::SupervisorBoundary;
    use cma_runtime_wire::wire::v4::{
        BootstrapRuntimePayload, BootstrapRuntimeResponse, InitializeWorkspaceResponse,
        BOOTSTRAP_RUNTIME_PATH, INITIALIZE_WORKSPACE_PATH,
    };

    assert_eq!(std::process::id(), 1, "test requires its own PID namespace");
    let root = fixture_root("setup-install-daemon");
    let config = retained_config(&root);
    let supervisor = Supervisor::start(config.clone(), SupervisorBoundary::default())
        .await
        .unwrap();
    // As in the canary, an installation command leaves a detached process.
    let pid_file = root.join("daemon.pid");
    let mut install = commands();
    install.commands.push(format!(
        r#"setsid /bin/sh -c 'printf "%s\n" "$$" > "{0}"; exec /bin/sleep 60' >/dev/null 2>&1 &
while ! IFS= read -r recorded 2>/dev/null < "{0}"; do /bin/sleep 0.01; done"#,
        pid_file.display()
    ));
    let bootstrap = fenced_v4(
        &supervisor,
        1,
        1,
        None,
        BootstrapRuntimePayload {
            rt_op_id: "1".repeat(64),
            credential: test_credential(),
            install,
            default_workspace: workspace_plan("default", "project"),
        },
    );
    let _: BootstrapRuntimeResponse =
        receipt(submit(&supervisor, BOOTSTRAP_RUNTIME_PATH, &bootstrap).await);
    let [daemon] = wait_for_pids(&pid_file, Duration::from_secs(5)).await;

    let mut setup = commands();
    setup.commands.push("touch setup-ran".into());
    let initialize = fenced_v4(
        &supervisor,
        2,
        2,
        None,
        InitializeWorkspacePayload {
            rt_op_id: "2".repeat(64),
            workspace: workspace_plan("canary", "canary"),
            setup,
        },
    );
    let first: InitializeWorkspaceResponse =
        receipt(submit(&supervisor, INITIALIZE_WORKSPACE_PATH, &initialize).await);
    let replay: InitializeWorkspaceResponse =
        receipt(submit(&supervisor, INITIALIZE_WORKSPACE_PATH, &initialize).await);
    assert_eq!(replay.receipt, first.receipt);
    assert_eq!(first.receipt.setup_commands.len(), 1);
    assert!(config.home.join("canary/setup-ran").is_file());
    let alive = crate::writer_process::process_table()
        .unwrap()
        .get(&daemon)
        .is_some_and(|process| !matches!(process.state, 'Z' | 'X'));
    assert_eq!(unsafe { libc::kill(daemon, libc::SIGKILL) }, 0);
    assert!(alive);
    drop(supervisor);
    fs::remove_dir_all(root).unwrap();
}
