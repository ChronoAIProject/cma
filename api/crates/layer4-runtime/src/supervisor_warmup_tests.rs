use std::sync::Arc;

use axum::http::StatusCode;
use cma_runtime_wire::agent::{AgentSlot, HomeFile};
use cma_runtime_wire::wire::v4::*;
use cma_runtime_wire::workspace::WorkspaceSource;

use crate::supervisor::restore_tests::{
    bootstrap, credential, post, post_with_headers, receipt, Fixture,
};

#[path = "supervisor_warmup_owner_tests.rs"]
mod owner_tests;
#[cfg(target_os = "linux")]
use owner_tests::agent_headers;
use owner_tests::{adopt_with_sandbox_ownership, sandbox_headers};

#[tokio::test]
async fn warm_process_and_setup_are_reused_after_credential_binding() {
    let fixture = Fixture::new();
    let supervisor = fixture.start().await;
    let workspace = WorkspacePlan {
        workspace_id: "workspace-warm".into(),
        name: "warm".into(),
        source: WorkspaceSource::Init,
        clone_depth: 1,
        repository_connection_id: None,
    };
    let setup = CommandPlan {
        commands: vec![
            "printf prepared >> preparation-count".into(),
            "printf owner >> identity-count".into(),
        ],
        timeout_seconds: 5,
        total_timeout_seconds: 10,
        output_limit_bytes: 1024,
    };
    let init = |operation: u64| InitializeWorkspacePayload {
        rt_op_id: format!("{operation:064x}"),
        workspace: workspace.clone(),
        setup: setup.clone(),
    };
    let before = fixture.request(&supervisor, 1, init(100));
    let (status, body) = post(&supervisor, INITIALIZE_WORKSPACE_PATH, &before).await;
    assert!(!status.is_success());
    assert!(String::from_utf8_lossy(&body).contains("credential_not_installed"));
    assert!(!fixture.config.home.join("warm/identity-count").exists());

    let bootstrap = fixture.request(&supervisor, 2, bootstrap(101, vec![]));
    let _: BootstrapRuntimeResponse =
        receipt(&supervisor, BOOTSTRAP_RUNTIME_PATH, &bootstrap).await;
    let initialize = fixture.request(&supervisor, 3, init(102));
    let prepared: InitializeWorkspaceResponse =
        receipt(&supervisor, INITIALIZE_WORKSPACE_PATH, &initialize).await;
    let slot = AgentSlot::new("warm-agent");
    let resources = AgentResourcePlan {
        agent_id: slot.clone(),
        worktree: WorktreeTarget {
            workspace: workspace.name,
            name: "agent-tree".into(),
        },
        base: prepared.receipt.workspace.resolved_commit.clone(),
        files: vec![HomeFile {
            path: "profile.txt".into(),
            bytes: b"prepared profile".to_vec(),
        }],
        symlinks: vec![],
        skills: vec![],
    };
    let launch = AgentProcessPlan {
        program: "/bin/sh".into(),
        args: vec![
            "-c".into(),
            r#"
while IFS= read -r request; do
    id=$(printf '%s\n' "$request" | sed -nE 's/.*"id":[[:space:]]*("[^"]*"|[0-9]+).*/\1/p')
    case "$request" in
        *session/new*) result='{"sessionId":"warm-conversation"}' ;;
        *session/load*) result='{}' ;;
        *) result='{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}' ;;
    esac
    printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
done
"#
            .into(),
        ],
        env: Default::default(),
    };
    let mut open = fixture.request(
        &supervisor,
        4,
        OpenAgentCompletePayload {
            rt_op_id: format!("{:064x}", 103),
            resources: resources.clone(),
            launch: launch.clone(),
        },
    );
    open.provenance.as_mut().unwrap().workspace_id = Some("workspace-warm".into());
    let opened: OpenAgentCompleteResponse =
        receipt(&supervisor, OPEN_AGENT_COMPLETE_PATH, &open).await;
    let bridge = supervisor.bridge(slot.as_str()).await.unwrap();
    assert!(!bridge.is_ended());

    let mut credential = credential();
    credential.custody_generation = Some(2);
    let mut adopt = fixture.request(
        &supervisor,
        5,
        PrepareAgentResourcesPayload {
            rt_op_id: format!("{:064x}", 104),
            credential,
            resources,
            conversation_id: opened.receipt.conversation_id.clone(),
            launch,
        },
    );
    adopt.provenance.as_mut().unwrap().workspace_id = Some("workspace-warm".into());
    let (adopted, successor, agent_owner) =
        adopt_with_sandbox_ownership(&supervisor, &open, adopt).await;
    assert_eq!(agent_owner.agent_id, slot.as_str());
    assert_eq!(adopted.receipt.resources, opened.receipt.resources);
    assert_eq!(
        adopted.receipt.conversation_id,
        opened.receipt.conversation_id
    );
    assert!(Arc::ptr_eq(
        &bridge,
        &supervisor.bridge(slot.as_str()).await.unwrap()
    ));
    let (status, body) = post_with_headers(
        &supervisor,
        INITIALIZE_WORKSPACE_PATH,
        &initialize,
        sandbox_headers(&successor),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let replay: InitializeWorkspaceResponse = serde_json::from_slice(&body).unwrap();
    assert_eq!(replay, prepared);
    let workspace = fixture.config.home.join("warm");
    assert_eq!(
        std::fs::read(workspace.join("preparation-count")).unwrap(),
        b"prepared"
    );
    assert_eq!(
        std::fs::read(workspace.join("identity-count")).unwrap(),
        b"owner"
    );
    assert_eq!(
        std::fs::read(fixture.config.agent_home(slot.as_str()).join("profile.txt")).unwrap(),
        b"prepared profile"
    );

    // The strict Stop endpoint requires Linux process evidence.
    #[cfg(target_os = "linux")]
    {
        let mut stop = fixture.request(
            &supervisor,
            8,
            StopAgentPayload {
                rt_op_id: format!("{:064x}", 105),
                slot,
            },
        );
        stop.provenance.as_mut().unwrap().workspace_id = Some("workspace-warm".into());
        let (status, body) = post_with_headers(
            &supervisor,
            "/runtime/control",
            &ControlRequest::StopAgent(stop),
            agent_headers(&agent_owner),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
        let response: ControlResponse = serde_json::from_slice(&body).unwrap();
        let ControlResponse::StopAgent(stopped) = response else {
            panic!("expected process-zero receipt");
        };
        assert_eq!(stopped.receipt.live_processes, 0);
        assert!(supervisor.bridge("warm-agent").await.is_none());
    }
}

#[cfg(target_os = "linux")]
mod batch {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use cma_runtime_wire::agent::AgentSlot;
    use cma_runtime_wire::runtime_bootstrap::validate_reopen_batch_receipt;
    use cma_runtime_wire::wire::v4::*;
    use cma_runtime_wire::wire::FencedRequest;

    use crate::supervisor::restore_tests::{bootstrap, credential, receipt, Fixture};
    use crate::supervisor::{Supervisor, SupervisorBoundary};

    impl Fixture {
        async fn start_before_sweeper(&self) -> Arc<Supervisor> {
            let prepared =
                Supervisor::prepare_supervisor(self.config.clone(), SupervisorBoundary::default())
                    .await
                    .unwrap();
            Supervisor::finish_startup(prepared).await.unwrap()
        }

        async fn restart_before_sweeper(&self) -> Arc<Supervisor> {
            use std::time::Duration;

            // SQLite closes its connection and releases custody on its worker.
            let prepared = tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    match Supervisor::prepare_supervisor(
                        self.config.clone(),
                        SupervisorBoundary::default(),
                    )
                    .await
                    {
                        Err(error) if error.code == "mutation_ledger_writer_held" => {
                            tokio::time::sleep(Duration::from_millis(10)).await;
                        }
                        result => return result.unwrap(),
                    }
                }
            })
            .await
            .expect("previous runtime ledger writer released custody");
            Supervisor::finish_startup(prepared).await.unwrap()
        }
    }

    const AGENT: &str = r#"
if [ -d "$2/deleted-project" ]; then exit 13; fi
printf 'spawn\n' >> "$3/$1"
while IFS= read -r request; do
    id=$(printf '%s\n' "$request" | sed -nE 's/.*"id":[[:space:]]*("[^"]*"|[0-9]+).*/\1/p')
    case "$request" in
        *session/new*)
            mkdir -p "$HOME/sessions" || exit 16
            printf '{"payload":{"id":"%s"}}\n' "$1" > "$HOME/sessions/retained.jsonl" || exit 17
            result=$(printf '{"sessionId":"%s"}' "$1") ;;
        *session/load*)
            case "$request" in *"\"sessionId\":\"$1\""*) ;; *) exit 14 ;; esac
            result='{}' ;;
        *) result='{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}' ;;
    esac
    printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
done
"#;

    fn launch(fixture: &Fixture, slot: &str) -> AgentProcessPlan {
        AgentProcessPlan {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                AGENT.into(),
                "fixture-agent".into(),
                slot.into(),
                fixture.config.home.to_str().unwrap().into(),
                fixture.root.to_str().unwrap().into(),
            ],
            env: BTreeMap::new(),
        }
    }

    // The shell writes its marker before reading stdin. EOF lets it finish that
    // write and exit even if the test runs ahead of the newly launched shell.
    async fn finish_batch_agent(bridge: &crate::bridge::Bridge) {
        bridge.seal_slot_ingress().await;
        tokio::time::timeout(std::time::Duration::from_secs(5), bridge.wait_reaped())
            .await
            .expect("batch fixture Agent must exit on EOF")
            .unwrap();
    }

    async fn retained_batch() -> (
        Fixture,
        Arc<Supervisor>,
        FencedRequest<RestoreAndReopenBatchPayload>,
    ) {
        let mut fixture = Fixture::new();
        let original = fixture.start_before_sweeper().await;
        let install = fixture.request(&original, 1, bootstrap(11, vec![]));
        let initialized: BootstrapRuntimeResponse =
            receipt(&original, BOOTSTRAP_RUNTIME_PATH, &install).await;
        let workspace = initialized.receipt.default_workspace;
        let mut agents = Vec::new();
        for (index, name) in ["left", "bad", "right"].into_iter().enumerate() {
            let slot = AgentSlot::new(name);
            let launch = launch(&fixture, name);
            let mut open = fixture.request(
                &original,
                2,
                OpenAgentCompletePayload {
                    rt_op_id: format!("{:064x}", 20 + index),
                    resources: AgentResourcePlan {
                        agent_id: slot.clone(),
                        worktree: WorktreeTarget {
                            workspace: workspace.name.clone(),
                            name: name.into(),
                        },
                        base: workspace.resolved_commit.clone(),
                        files: vec![],
                        symlinks: vec![],
                        skills: vec![],
                    },
                    launch: launch.clone(),
                },
            );
            open.provenance.as_mut().unwrap().workspace_id = Some(workspace.workspace_id.clone());
            let opened: OpenAgentCompleteResponse =
                receipt(&original, OPEN_AGENT_COMPLETE_PATH, &open).await;
            let mut stop = fixture.request(
                &original,
                3,
                StopAgentPayload {
                    rt_op_id: format!("{:064x}", 30 + index),
                    slot: slot.clone(),
                },
            );
            stop.provenance.as_mut().unwrap().workspace_id = Some(workspace.workspace_id.clone());
            let response: ControlResponse = receipt(
                &original,
                "/runtime/control",
                &ControlRequest::StopAgent(stop),
            )
            .await;
            let ControlResponse::StopAgent(stopped) = response else {
                panic!("missing strict Stop receipt");
            };
            assert_eq!(stopped.receipt.live_processes, 0);
            agents.push(ReopenAgent {
                agent_id: slot,
                conversation_id: opened.receipt.conversation_id,
                cwd: opened.receipt.resources.worktree_path,
                home: opened.receipt.resources.home,
                launch,
            });
        }
        drop(original);
        for name in ["left", "bad", "right"] {
            let _ = std::fs::remove_file(fixture.root.join(name));
        }
        std::fs::write(
            fixture
                .config
                .agent_home("bad")
                .join("sessions/retained.jsonl"),
            b"{\"payload\":{\"id\":\"bad\"}}\n{CORRUPT_JSON\n",
        )
        .unwrap();

        let deleted = fixture.config.home.join("deleted-project");
        std::fs::create_dir_all(deleted.join(".git/info")).unwrap();
        std::fs::write(
            deleted.join(".git/info/cma-workspace-id"),
            b"retired-workspace",
        )
        .unwrap();
        fixture.config.generation += 1;
        // The test inspects the rename before the background sweeper reclaims it.
        let successor = fixture.restart_before_sweeper().await;
        let request = fixture.request(
            &successor,
            4,
            RestoreAndReopenBatchPayload {
                rt_op_id: format!("{:064x}", 40),
                credential: credential(),
                pending_dir_tombstones: vec![RetainedDirectoryTombstone {
                    home_identity: fixture.config.home_identity.clone().unwrap(),
                    incarnation_id: "retired-workspace".into(),
                    path: deleted.to_str().unwrap().into(),
                }],
                agents,
            },
        );
        (fixture, successor, request)
    }

    #[tokio::test]
    async fn v4_restore_tombstones_precede_concurrent_reopen() {
        let (fixture, supervisor, request) = retained_batch().await;
        let response: RestoreAndReopenBatchResponse =
            receipt(&supervisor, RESTORE_AND_REOPEN_BATCH_PATH, &request).await;
        validate_reopen_batch_receipt(&request, &response).unwrap();
        assert!(!fixture.config.home.join("deleted-project").exists());
        let mut entries = std::fs::read_dir(fixture.config.home.join(".trash")).unwrap();
        let directory = entries.next().unwrap().unwrap().path();
        assert_eq!(
            std::fs::read(directory.join(".git/info/cma-workspace-id")).unwrap(),
            b"retired-workspace"
        );
        // Batch reopen registers healthy slots as dormant with zero eager spawns.
        for slot in ["left", "right", "bad"] {
            assert!(supervisor.bridge(slot).await.is_none());
            assert!(!fixture.root.join(slot).exists());
        }
        assert!(supervisor.has_dormant_slot("left").await);
        assert!(supervisor.has_dormant_slot("right").await);
        assert!(!supervisor.has_dormant_slot("bad").await);

        // Concurrent attach attempts coalesce cleanly into a single bridge spawn.
        let (first_left, second_left, right) = tokio::join!(
            supervisor.ensure_bridge("left"),
            supervisor.ensure_bridge("left"),
            supervisor.ensure_bridge("right"),
        );
        let first_left = first_left.unwrap().unwrap();
        let second_left = second_left.unwrap().unwrap();
        assert!(Arc::ptr_eq(&first_left, &second_left));
        let right = right.unwrap().unwrap();
        tokio::join!(finish_batch_agent(&first_left), finish_batch_agent(&right));
        assert!(!supervisor.has_dormant_slot("left").await);
        assert!(!supervisor.has_dormant_slot("right").await);
        assert_eq!(
            std::fs::read(fixture.root.join("left")).unwrap(),
            b"spawn\n"
        );
        assert_eq!(
            std::fs::read(fixture.root.join("right")).unwrap(),
            b"spawn\n"
        );
    }

    #[tokio::test]
    async fn retained_directory_identity_survives_device_renumbering() {
        use std::os::unix::fs::MetadataExt;

        use cma_runtime_wire::ConversationId;
        use serde_json::json;
        let mut fixture = Fixture::new();
        let original = fixture.start_before_sweeper().await;
        let install = fixture.request(&original, 1, bootstrap(11, vec![]));
        let initialized: BootstrapRuntimeResponse =
            receipt(&original, BOOTSTRAP_RUNTIME_PATH, &install).await;
        let workspace = initialized.receipt.default_workspace;
        let repository = fixture.config.home.join(&workspace.name);
        let mut agents = Vec::new();
        for name in ["left", "right"] {
            let home = fixture.config.agent_home(name);
            std::fs::create_dir_all(home.join("sessions")).unwrap();
            std::fs::write(
                home.join("sessions/retained.jsonl"),
                format!("{{\"payload\":{{\"id\":\"{name}\"}}}}\n"),
            )
            .unwrap();
            let cwd = crate::worktree::expected_path(&fixture.config.home, &workspace.name, name);
            let operation = format!("{:064x}", agents.len() + 20);
            let branch = crate::worktree::slot_branch(name, &operation);
            let status = std::process::Command::new("git")
                .current_dir(&repository)
                .args(["worktree", "add", "-b", &branch])
                .arg(&cwd)
                .arg(&workspace.resolved_commit)
                .status()
                .unwrap();
            assert!(status.success());
            let registered = repository.join(".git/worktrees").join(name);
            let identity = |path: &std::path::Path| {
                let stat = std::fs::metadata(path).unwrap();
                json!({"device": stat.dev() ^ 1, "inode": stat.ino()})
            };
            // The prior runtime has already stopped these slots and released their writers.
            let record = json!({
                "slot": name, "workspace": workspace.workspace_id,
                "worktree": {"workspace":workspace.name,"name":name}, "operation":operation,
                "resources": {"agent_id":name,"worktree_path":cwd,"branch":branch,
                    "base_commit":workspace.resolved_commit,"home":home},
                "home_identity":identity(&home), "worktree_identity":identity(&cwd),
                "registration":[registered,identity(&registered)], "conversation":name, "writer":null
            });
            std::fs::write(
                home.parent().unwrap().join("slot.json"),
                serde_json::to_vec(&record).unwrap(),
            )
            .unwrap();
            agents.push(ReopenAgent {
                agent_id: AgentSlot::new(name),
                conversation_id: ConversationId::new(name),
                home: home.to_str().unwrap().into(),
                cwd: cwd.to_str().unwrap().into(),
                launch: launch(&fixture, name),
            });
        }
        let right_home = fixture.config.agent_home("right");
        let prior_home = right_home.with_file_name("prior-home");
        let session = std::path::Path::new("sessions/retained.jsonl");
        std::fs::rename(&right_home, &prior_home).unwrap();
        std::fs::create_dir_all(right_home.join("sessions")).unwrap();
        std::fs::copy(prior_home.join(session), right_home.join(session)).unwrap();
        assert_ne!(
            std::fs::metadata(&right_home).unwrap().ino(),
            std::fs::metadata(&prior_home).unwrap().ino()
        );
        let refused_record = right_home.parent().unwrap().join("slot.json");
        let record_bytes = std::fs::read(&refused_record).unwrap();
        drop(original);
        fixture.config.generation += 1;
        let supervisor = fixture.restart_before_sweeper().await;
        let request = fixture.request(
            &supervisor,
            4,
            RestoreAndReopenBatchPayload {
                rt_op_id: format!("{:064x}", 40),
                credential: credential(),
                pending_dir_tombstones: vec![],
                agents,
            },
        );
        let transcript = fixture
            .config
            .agent_home("right")
            .join("sessions/retained.jsonl");
        let git_file = std::path::Path::new(&request.request.agents[1].cwd).join(".git");
        let git_bytes = std::fs::read(&git_file).unwrap();
        let registration = repository.join(".git/worktrees/right/gitdir");
        let registration_bytes = std::fs::read(&registration).unwrap();
        let history = std::fs::read(&transcript).unwrap();
        let response: RestoreAndReopenBatchResponse =
            receipt(&supervisor, RESTORE_AND_REOPEN_BATCH_PATH, &request).await;
        validate_reopen_batch_receipt(&request, &response).unwrap();
        let [AgentReopenOutcome::Reopened(left), AgentReopenOutcome::AgentFault(right)] =
            response.receipt.agents.as_slice()
        else {
            panic!("expected retained conversation after device renumbering and refusal for changed inode: {:?}", response.receipt.agents);
        };
        assert_eq!(
            left.conversation_id,
            request.request.agents[0].conversation_id
        );
        assert_eq!(right.agent_id.as_str(), "right");
        assert_eq!(right.code, "agent_slot_identity_changed");
        assert!(!supervisor.has_dormant_slot("right").await);
        assert!(supervisor.bridge("right").await.is_none());
        assert_eq!(std::fs::read(&refused_record).unwrap(), record_bytes);
        assert_eq!(std::fs::read(prior_home.join(session)).unwrap(), history);
        assert_eq!(std::fs::read(transcript).unwrap(), history);
        assert_eq!(std::fs::read(git_file).unwrap(), git_bytes);
        assert_eq!(std::fs::read(registration).unwrap(), registration_bytes);
    }

    #[tokio::test]
    async fn v4_restore_one_bad_session_keeps_two_original_conversations() {
        let (fixture, supervisor, request) = retained_batch().await;
        let response: RestoreAndReopenBatchResponse =
            receipt(&supervisor, RESTORE_AND_REOPEN_BATCH_PATH, &request).await;
        validate_reopen_batch_receipt(&request, &response).unwrap();
        let [AgentReopenOutcome::Reopened(left), AgentReopenOutcome::AgentFault(bad), AgentReopenOutcome::Reopened(right)] =
            response.receipt.agents.as_slice()
        else {
            panic!("expected two healthy slots and an isolated bad slot");
        };
        assert_eq!(
            left.conversation_id,
            request.request.agents[0].conversation_id
        );
        assert_eq!(
            right.conversation_id,
            request.request.agents[2].conversation_id
        );
        assert_eq!(bad.agent_id.as_str(), "bad");
        assert_eq!(bad.code, "conversation_corrupt");
        assert!(supervisor.bridge("bad").await.is_none());
        assert!(!supervisor.has_dormant_slot("bad").await);
        assert!(fixture.config.agent_home("bad").is_dir());
        assert!(crate::supervisor::agent::receipts::SlotBinding::read(
            &fixture.config,
            &bad.agent_id
        )
        .unwrap()
        .unwrap()
        .writer
        .is_none());

        // Stopping a still-dormant slot clears its writer cleanly with zero spawns.
        let right_binding =
            crate::supervisor::agent::receipts::SlotBinding::read(&fixture.config, &right.agent_id)
                .unwrap()
                .unwrap();
        let mut stop_right = fixture.request(
            &supervisor,
            5,
            StopAgentPayload {
                rt_op_id: format!("{:064x}", 45),
                slot: right.agent_id.clone(),
            },
        );
        stop_right.provenance.as_mut().unwrap().workspace_id = Some(right_binding.workspace);
        let stopped: ControlResponse = receipt(
            &supervisor,
            "/runtime/control",
            &ControlRequest::StopAgent(stop_right),
        )
        .await;
        let ControlResponse::StopAgent(stopped) = stopped else {
            panic!("expected StopAgent receipt for dormant slot");
        };
        assert_eq!(stopped.receipt.live_processes, 0);
        assert!(!supervisor.has_dormant_slot("right").await);
        assert!(!fixture.root.join("right").exists());
        assert!(crate::supervisor::agent::receipts::SlotBinding::read(
            &fixture.config,
            &right.agent_id
        )
        .unwrap()
        .unwrap()
        .writer
        .is_none());
    }

    #[tokio::test]
    async fn v4_batch_reply_loss_cannot_reopen_an_agent_twice() {
        let (fixture, supervisor, mut request) = retained_batch().await;
        let first: RestoreAndReopenBatchResponse =
            receipt(&supervisor, RESTORE_AND_REOPEN_BATCH_PATH, &request).await;
        let left = supervisor.ensure_bridge("left").await.unwrap().unwrap();
        request.authority_fence = 5;
        let replay: RestoreAndReopenBatchResponse =
            receipt(&supervisor, RESTORE_AND_REOPEN_BATCH_PATH, &request).await;
        validate_reopen_batch_receipt(&request, &replay).unwrap();
        assert_eq!(replay.receipt, first.receipt);
        assert_eq!(replay.authority_fence, 5);
        assert!(Arc::ptr_eq(
            &left,
            &supervisor.bridge("left").await.unwrap()
        ));
        assert!(supervisor.has_dormant_slot("right").await);
        finish_batch_agent(&left).await;
        assert_eq!(
            std::fs::read(fixture.root.join("left")).unwrap(),
            b"spawn\n"
        );
        assert!(!fixture.root.join("right").exists());
        assert!(!fixture.root.join("bad").exists());
    }

    #[tokio::test]
    async fn v4_batch_successor_reloads_conversations_before_receipting() {
        let (mut fixture, original, mut request) = retained_batch().await;
        let first: RestoreAndReopenBatchResponse =
            receipt(&original, RESTORE_AND_REOPEN_BATCH_PATH, &request).await;
        validate_reopen_batch_receipt(&request, &first).unwrap();
        let overlap =
            Supervisor::prepare_supervisor(fixture.config.clone(), SupervisorBoundary::default())
                .await
                .err()
                .expect("the live predecessor holds the runtime ledger");
        assert_eq!(overlap.code, "mutation_ledger_writer_held");
        for slot in ["left", "right"] {
            // Materialize and reap the old processes without clearing their durable writer records.
            let bridge = original.ensure_bridge(slot).await.unwrap().unwrap();
            finish_batch_agent(&bridge).await;
        }
        drop(original);

        fixture.config.generation += 1;
        let successor = fixture.restart_before_sweeper().await;
        assert!(successor.bridge("left").await.is_none());
        assert!(successor.bridge("right").await.is_none());
        assert!(!crate::supervisor::restore_tests::post(
            &successor,
            RESTORE_AND_REOPEN_BATCH_PATH,
            &request
        )
        .await
        .0
        .is_success());

        let provenance = request.provenance.as_mut().unwrap();
        provenance.runtime.generation = fixture.config.generation;
        provenance.runtime.boot_id = successor.boot_id().into();
        request.authority_fence += 1;
        let replay: RestoreAndReopenBatchResponse =
            receipt(&successor, RESTORE_AND_REOPEN_BATCH_PATH, &request).await;
        validate_reopen_batch_receipt(&request, &replay).unwrap();
        assert_eq!(replay.receipt, first.receipt);
        assert!(successor.has_dormant_slot("left").await);
        assert!(successor.has_dormant_slot("right").await);
        assert!(successor.bridge("left").await.is_none());
        assert!(successor.bridge("right").await.is_none());
        for slot in ["left", "right"] {
            let bridge = successor.ensure_bridge(slot).await.unwrap().unwrap();
            finish_batch_agent(&bridge).await;
            assert_eq!(
                std::fs::read(fixture.root.join(slot)).unwrap(),
                b"spawn\nspawn\n"
            );
        }
        assert!(!fixture.root.join("bad").exists());
    }

    #[tokio::test]
    async fn v4_restore_without_tombstones_merges_prior_clear_and_claim_and_isolates_invalid_session(
    ) {
        use crate::supervisor::agent::receipts::{SlotBinding, SlotWriter};

        let (fixture, supervisor, mut request) = retained_batch().await;
        std::fs::remove_dir_all(fixture.config.home.join("deleted-project")).unwrap();
        request.request.pending_dir_tombstones.clear();
        for name in ["left", "bad", "right"] {
            let slot = AgentSlot::new(name);
            let mut binding = SlotBinding::read(&fixture.config, &slot).unwrap().unwrap();
            binding.writer = Some(SlotWriter {
                boot: "f".repeat(32),
                operation: binding.operation.clone(),
            });
            binding.write(&fixture.config).unwrap();
        }
        std::fs::remove_file(
            fixture
                .config
                .agent_home("bad")
                .join("sessions/retained.jsonl"),
        )
        .unwrap();

        let response: RestoreAndReopenBatchResponse =
            receipt(&supervisor, RESTORE_AND_REOPEN_BATCH_PATH, &request).await;
        validate_reopen_batch_receipt(&request, &response).unwrap();
        let [AgentReopenOutcome::Reopened(left), AgentReopenOutcome::AgentFault(bad), AgentReopenOutcome::Reopened(right)] =
            response.receipt.agents.as_slice()
        else {
            panic!("expected two healthy slots and an isolated invalid session");
        };
        assert_eq!(
            left.conversation_id,
            request.request.agents[0].conversation_id
        );
        assert_eq!(
            right.conversation_id,
            request.request.agents[2].conversation_id
        );
        assert_eq!(bad.agent_id.as_str(), "bad");
        assert_eq!(bad.code, "conversation_not_found");
        assert!(supervisor.has_dormant_slot("left").await);
        assert!(supervisor.has_dormant_slot("right").await);
        assert!(supervisor.bridge("left").await.is_none());
        assert!(supervisor.bridge("right").await.is_none());
        assert!(supervisor.bridge("bad").await.is_none());
        assert!(!supervisor.has_dormant_slot("bad").await);
        assert!(!fixture.root.join("bad").exists());
        for name in ["left", "right"] {
            let binding = SlotBinding::read(&fixture.config, &AgentSlot::new(name))
                .unwrap()
                .unwrap();
            assert_eq!(
                binding.writer.as_ref().map(|w| w.boot.as_str()),
                Some(supervisor.boot_id())
            );
            let bridge = supervisor.ensure_bridge(name).await.unwrap().unwrap();
            finish_batch_agent(&bridge).await;
        }
        assert!(SlotBinding::read(&fixture.config, &bad.agent_id)
            .unwrap()
            .unwrap()
            .writer
            .is_none());
    }
}
