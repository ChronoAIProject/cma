use crate::install::InstallIntent;
#[cfg(target_os = "linux")]
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(target_os = "linux")]
use cma_runtime_wire::agent::HomeFile;
use cma_runtime_wire::runtime::RuntimeCredential;
use cma_runtime_wire::wire::v4::CredentialPlan;
#[cfg(target_os = "linux")]
use cma_runtime_wire::wire::v4::*;

use super::*;

fn root(name: &str) -> PathBuf {
    let root = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("cma-supervisor-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    root
}

fn supervisor(config: RuntimeConfig) -> Arc<Supervisor> {
    Supervisor::new(config, SupervisorBoundary::default()).unwrap()
}

fn cleanup(home: &Path) {
    std::fs::remove_dir_all(home).unwrap();
    let _ = std::fs::remove_dir_all(home.with_extension("checkpoints"));
    let _ = std::fs::remove_dir_all(home.with_extension("runtime-state"));
}

fn corrupt_workspace_journal(config: &RuntimeConfig) {
    let directory = config.state_root.join("workspace-operations");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join(format!("{}.json", "0".repeat(64))),
        b"{broken",
    )
    .unwrap();
}

fn corrupt_install_journal(config: &RuntimeConfig) {
    std::fs::write(
        config
            .checkpoint_root
            .join("runtime-state")
            .join("install-v2.json"),
        b"{broken",
    )
    .unwrap();
}

async fn deliver_credential(supervisor: &Supervisor, operation_id: &str) -> Result<()> {
    let _operation = supervisor.operation_gate.write().await;
    supervisor.recover_journals_locked().await?;
    supervisor
        .install_credential_for_test(
            operation_id,
            &CredentialPlan {
                value: RuntimeCredential::new("test-credential"),
                custody_generation: Some(1),
                github_route: None,
            },
        )
        .await
}

#[cfg(target_os = "linux")]
async fn wait_for_contents(path: &Path, expected: &[u8]) {
    tokio::time::timeout(Duration::from_secs(3), async {
        while !std::fs::read(path).is_ok_and(|contents| contents == expected) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("agent produced its complete fixture file");
}

fn bounded_install(
    operation: &str,
    commands: Vec<String>,
    timeout_seconds: u64,
    output_limit_bytes: u32,
) -> InstallIntent {
    InstallIntent::from_plan(
        operation,
        cma_runtime_wire::wire::v4::CommandPlan {
            commands,
            timeout_seconds,
            total_timeout_seconds: cma_runtime_wire::runtime::DEFAULT_TOTAL_TIMEOUT_SECONDS,
            output_limit_bytes,
        },
    )
}

#[tokio::test]
async fn credential_is_refused_until_install_completes() {
    let home = root("credential-order");
    let supervisor = supervisor(RuntimeConfig::for_test(home.clone()));
    let rejected = deliver_credential(&supervisor, "too-early")
        .await
        .unwrap_err();
    assert_eq!(rejected.code, "install_not_completed");
    assert_eq!(supervisor.phase().await, Phase::Provisioned);
    cleanup(&home);
}

#[tokio::test]
async fn startup_refuses_to_serve_with_any_corrupt_workspace_journal() {
    let home = root("startup-journal-corrupt");
    let config = RuntimeConfig::for_test(home.clone());
    corrupt_workspace_journal(&config);
    let result = Supervisor::start(config, SupervisorBoundary::default()).await;
    let error = match result {
        Ok(_) => panic!("startup accepted a corrupt workspace journal"),
        Err(error) => error,
    };
    assert_eq!(error.code, "workspace_journal_corrupt");
    cleanup(&home);
}

#[tokio::test]
async fn install_and_credential_validate_workspace_journals_before_mutating() {
    let home = root("unrelated-journal-corrupt");
    let config = RuntimeConfig::for_test(home.clone());
    let supervisor = supervisor(config.clone());
    corrupt_workspace_journal(&config);

    let install = supervisor
        .prepare_installation_for_test(&InstallIntent::new(
            "install-blocked-by-journal",
            vec!["touch must-not-run".into()],
        ))
        .await
        .unwrap_err();
    assert_eq!(install.code, "workspace_journal_corrupt");
    assert!(!home.join("must-not-run").exists());

    let credential = deliver_credential(&supervisor, "also-blocked")
        .await
        .unwrap_err();
    assert_eq!(credential.code, "workspace_journal_corrupt");
    cleanup(&home);
}

#[tokio::test]
async fn an_identical_install_replay_returns_the_receipt_without_rerunning_commands() {
    let home = root("install-replay");
    let supervisor = supervisor(RuntimeConfig::for_test(home.clone()));
    let request = bounded_install(
        "install-replay",
        vec!["printf 'ran\\n' >> install-runs".into()],
        5,
        32 * 1024,
    );

    let first = supervisor
        .prepare_installation_for_test(&request)
        .await
        .unwrap();
    let replay = supervisor
        .prepare_installation_for_test(&request)
        .await
        .unwrap();
    assert_eq!(replay, first);
    assert_eq!(
        std::fs::read_to_string(home.join("install-runs")).unwrap(),
        "ran\n"
    );

    deliver_credential(&supervisor, "credential-1")
        .await
        .unwrap();
    let credentialed_replay = supervisor
        .prepare_installation_for_test(&request)
        .await
        .unwrap();
    assert_eq!(credentialed_replay, first);

    let mismatch = supervisor
        .prepare_installation_for_test(&bounded_install(
            "install-replay",
            vec!["touch must-not-run".into()],
            5,
            32 * 1024,
        ))
        .await
        .unwrap_err();
    assert_eq!(mismatch.code, "install_replay_mismatch");
    assert!(!home.join("must-not-run").exists());
    cleanup(&home);
}

#[tokio::test]
async fn recreated_supervisor_recovers_completed_install_before_credential_delivery() {
    let home = root("recreated-install");
    let config = RuntimeConfig::for_test(home.clone());
    let first = supervisor(config.clone());
    first
        .prepare_installation_for_test(&InstallIntent::new(
            "install-before-recreation",
            vec!["printf 'ran\\n' >> install-runs".into()],
        ))
        .await
        .unwrap();
    drop(first);

    let recreated = supervisor(config);
    assert_eq!(recreated.phase().await, Phase::Installed);
    deliver_credential(&recreated, "after-recreation")
        .await
        .unwrap();
    assert_eq!(recreated.phase().await, Phase::Credentialed);
    assert_eq!(
        std::fs::read_to_string(home.join("install-runs")).unwrap(),
        "ran\n"
    );
    cleanup(&home);
}

#[tokio::test]
async fn post_start_install_corruption_fences_every_mutation() {
    let home = root("install-corrupt-after-start");
    let config = RuntimeConfig::for_test(home.clone());
    let supervisor = supervisor(config.clone());
    supervisor
        .prepare_installation_for_test(&InstallIntent::new("install-before-corruption", Vec::new()))
        .await
        .unwrap();
    deliver_credential(&supervisor, "before-corruption")
        .await
        .unwrap();
    corrupt_install_journal(&config);

    let blocked_install = supervisor
        .prepare_installation_for_test(&InstallIntent::new(
            "install-after-corruption",
            vec!["touch must-not-install".into()],
        ))
        .await
        .unwrap_err();
    assert_eq!(blocked_install.code, "install_state_invalid");
    assert!(!home.join("must-not-install").exists());

    let blocked_credential = deliver_credential(&supervisor, "after-corruption")
        .await
        .unwrap_err();
    assert_eq!(blocked_credential.code, "install_state_invalid");

    use sha2::{Digest, Sha256};
    let bytes = b"fixture skill archive".to_vec();
    let sha256 = format!("{:x}", Sha256::digest(&bytes));
    let archive = cma_runtime_wire::agent::SkillArchive {
        sha256: sha256.clone(),
        bytes,
    };
    let ResponseFrame::Failure(blocked_control) = supervisor
        .dispatch(RequestFrame::CacheSkillArchive(archive))
        .await
    else {
        panic!("skill cache accepted a corrupt install journal");
    };
    assert_eq!(blocked_control.code, "install_state_invalid");
    assert!(!config.state_root.join("warm-skills").join(sha256).exists());
    cleanup(&home);
}

#[tokio::test]
async fn proxy_is_absent_during_install_and_binds_after_credential() {
    let home = root("proxy-order");
    let reserved = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy_bind = reserved.local_addr().unwrap();
    drop(reserved);
    let mut config = RuntimeConfig::for_test(home.clone());
    config
        .process_env
        .insert("CHRONO_INSTALL_SECRET".into(), "hidden".into());
    config
        .process_env
        .insert("NYXID_INSTALL_SECRET".into(), "hidden".into());
    config.model_proxy = Some(crate::config::ProxyConfig {
        bind: proxy_bind,
        upstream: "http://127.0.0.1:1".into(),
        role: "model",
    });
    let supervisor = supervisor(config);
    let command = format!(
        r#"if [ "${{CHRONO_INSTALL_SECRET+set}}" = set ] || [ "${{NYXID_INSTALL_SECRET+set}}" = set ]; then exit 11; fi
if (exec 3<>/dev/tcp/127.0.0.1/{}) 2>/dev/null; then exit 12; fi
touch install-complete"#,
        proxy_bind.port()
    );
    supervisor
        .prepare_installation_for_test(&bounded_install(
            "install-proxy",
            vec![command],
            5,
            32 * 1024,
        ))
        .await
        .unwrap();
    assert!(home.join("install-complete").is_file());
    assert!(tokio::net::TcpStream::connect(proxy_bind).await.is_err());

    deliver_credential(&supervisor, "initial").await.unwrap();
    tokio::time::timeout(
        Duration::from_secs(2),
        tokio::net::TcpStream::connect(proxy_bind),
    )
    .await
    .expect("proxy connect completed")
    .expect("proxy listener is bound after credential delivery");
    cleanup(&home);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn complete_frame_sequence_uses_real_git_home_and_process() {
    use super::indexed_tests::fixture::{
        commands, fenced_v4, receipt, retained_config, submit, test_credential, workspace_plan,
    };
    use cma_runtime_wire::owner_protocol::{
        OwnerConfirmation, TransportOwner, OWNER_HEADER, OWNER_PROTOCOL_VERSION,
    };

    const WORKSPACE: &str = "wks_project";
    const SLOT: &str = "agent-1";
    let root = root("frame-sequence");
    let mut config = retained_config(&root);
    config
        .process_env
        .insert("CHRONO_POST_CREDENTIAL".into(), "chrono-visible".into());
    config
        .process_env
        .insert("NYXID_POST_CREDENTIAL".into(), "nyxid-visible".into());
    let agent_home = config.agent_home(SLOT);
    let home = config.home.clone();
    let supervisor = Supervisor::start(config, SupervisorBoundary::install().unwrap())
        .await
        .unwrap();
    let operation = |id: u64| format!("{id:064x}");
    let bootstrap = fenced_v4(
        &supervisor,
        1,
        1,
        None,
        BootstrapRuntimePayload {
            rt_op_id: operation(1),
            credential: test_credential(),
            install: CommandPlan {
                commands: vec!["touch installed".into()],
                ..commands()
            },
            default_workspace: workspace_plan("wks_default", "default"),
        },
    );
    let bootstrapped: BootstrapRuntimeResponse =
        receipt(submit(&supervisor, BOOTSTRAP_RUNTIME_PATH, &bootstrap).await);
    cma_runtime_wire::runtime_bootstrap::validate_bootstrap_receipt_for_home(
        &bootstrap,
        &bootstrapped,
        &home,
    )
    .unwrap();
    assert!(home.join("installed").is_file());

    let initialize = fenced_v4(
        &supervisor,
        1,
        1,
        None,
        InitializeWorkspacePayload {
            rt_op_id: operation(2),
            workspace: workspace_plan(WORKSPACE, "project"),
            setup: CommandPlan {
                commands: vec![
                    r#"printf '%s|%s|%s' "$CHRONO_POST_CREDENTIAL" "$NYXID_POST_CREDENTIAL" "$CMA_TEST_ENV" > setup-env"#
                        .into(),
                ],
                ..commands()
            },
        },
    );
    let initialized: InitializeWorkspaceResponse =
        receipt(submit(&supervisor, INITIALIZE_WORKSPACE_PATH, &initialize).await);
    assert_eq!(
        std::fs::read_to_string(home.join("project/setup-env")).unwrap(),
        "chrono-visible|nyxid-visible|visible"
    );

    let slot = AgentSlot::new(SLOT);
    let open = fenced_v4(
        &supervisor,
        1,
        1,
        Some(WORKSPACE),
        OpenAgentCompletePayload {
            rt_op_id: operation(3),
            resources: AgentResourcePlan {
                agent_id: slot.clone(),
                worktree: WorktreeTarget {
                    workspace: "project".into(),
                    name: SLOT.into(),
                },
                base: initialized.receipt.workspace.resolved_commit,
                files: vec![HomeFile {
                    path: "config.toml".into(),
                    bytes: b"model = \"test\"\n".to_vec(),
                }],
                symlinks: Vec::new(),
                skills: Vec::new(),
            },
            launch: AgentProcessPlan {
                program: "/bin/sh".into(),
                args: vec![
                    "-c".into(),
                    r#"mkdir -p "$HOME/sessions" || exit 16
printf '%s|%s|%s|%s' "$CHRONO_POST_CREDENTIAL" "$NYXID_POST_CREDENTIAL" "$AGENT_ONLY" "$CODEX_HOME" > "$HOME/environment"
printf '%s\n' '{"payload":{"id":"conversation-1"}}' > "$HOME/sessions/rollout.jsonl"
while IFS= read -r request; do
    case "$request" in
        *session/new*) result='{"sessionId":"conversation-1"}' ;;
        *) result='{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}' ;;
    esac
    id=$(printf '%s\n' "$request" | sed -nE 's/.*"id":[[:space:]]*("[^"]*"|[0-9]+).*/\1/p')
    printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
done"#
                        .into(),
                ],
                env: BTreeMap::from([
                    ("AGENT_ONLY".into(), "agent-visible".into()),
                    ("CODEX_HOME".into(), agent_home.to_str().unwrap().into()),
                ]),
            },
        },
    );
    let opened: OpenAgentCompleteResponse =
        receipt(submit(&supervisor, OPEN_AGENT_COMPLETE_PATH, &open).await);
    assert_eq!(opened.receipt.resources.agent_id, slot);
    assert_eq!(
        opened.receipt.conversation_id.0.as_ref() as &str,
        "conversation-1"
    );
    assert_eq!(
        std::fs::read(agent_home.join("config.toml")).unwrap(),
        b"model = \"test\"\n"
    );

    let expected_environment = format!(
        "chrono-visible|nyxid-visible|agent-visible|{}",
        agent_home.display()
    );
    wait_for_contents(
        &agent_home.join("environment"),
        expected_environment.as_bytes(),
    )
    .await;
    let captured = crate::conversation::capture_named(&agent_home, "conversation-1").unwrap();
    assert_eq!(captured.conversation_id, "conversation-1");
    assert_eq!(captured.archive_sha256.len(), 64);

    let owner = TransportOwner {
        protocol: OWNER_PROTOCOL_VERSION,
        agent_id: SLOT.into(),
        instance_id: "fixture-owner".into(),
        epoch: 1,
    };
    let challenge = supervisor
        .manager_ownership
        .challenge(owner.clone())
        .await
        .unwrap();
    supervisor
        .manager_ownership
        .confirm(OwnerConfirmation {
            owner: owner.clone(),
            nonce: challenge.nonce,
        })
        .await
        .unwrap();
    let stop = ControlRequest::StopAgent(fenced_v4(
        &supervisor,
        2,
        2,
        Some(WORKSPACE),
        StopAgentPayload {
            rt_op_id: operation(4),
            slot: slot.clone(),
        },
    ));
    let send = |path, body: Vec<u8>| {
        use axum::body::Body;
        use axum::http::Request;
        use tower::ServiceExt as _;

        crate::link::router(Arc::clone(&supervisor)).oneshot(
            Request::post(path)
                .header("content-type", "application/json")
                .header(OWNER_HEADER, owner.header().unwrap())
                .body(Body::from(body))
                .unwrap(),
        )
    };
    let response = send("/runtime/control", serde_json::to_vec(&stop).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 16_384)
        .await
        .unwrap();
    let ControlResponse::StopAgent(stopped) =
        receipt::<ControlResponse>((status, serde_json::from_slice(&bytes).unwrap()))
    else {
        panic!("expected a strict Stop receipt");
    };
    assert_eq!(stopped.receipt.live_processes, 0);
    assert!(agent_home.exists());

    let purge = fenced_v4(
        &supervisor,
        3,
        3,
        Some(WORKSPACE),
        PurgeAgentSlotPayload {
            rt_op_id: operation(5),
            slot,
            worktree: None,
        },
    );
    let response = send(
        "/runtime/agents/agent-1/purge",
        serde_json::to_vec(&purge).unwrap(),
    )
    .await
    .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 16_384)
        .await
        .unwrap();
    let purged: PurgeAgentSlotResponse = receipt((status, serde_json::from_slice(&bytes).unwrap()));
    assert_eq!(purged.receipt.slot.as_str(), SLOT);
    assert!(!agent_home.exists());
    assert!(!Path::new(&opened.receipt.resources.worktree_path).exists());

    let remove = fenced_v4(
        &supervisor,
        4,
        4,
        None,
        RemoveWorkspacePayload {
            rt_op_id: operation(6),
            workspace_id: WORKSPACE.into(),
            name: "project".into(),
            agent_slots: Vec::new(),
        },
    );
    let removed: RemoveWorkspaceResponse =
        receipt(submit(&supervisor, REMOVE_WORKSPACE_PATH, &remove).await);
    assert_eq!(removed.receipt.workspace_id, WORKSPACE);
    assert!(!home.join("project").exists());
    drop(supervisor);
    std::fs::remove_dir_all(root).unwrap();
}
