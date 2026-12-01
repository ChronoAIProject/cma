use std::path::PathBuf;
use std::sync::Arc;

use super::super::*;

pub(crate) mod v4_slots {
    use super::*;
    use layer3_adapter::wire::v4::*;

    pub(crate) struct SlotFixture {
        directory: PathBuf,
        config: RuntimeConfig,
        pub(crate) supervisor: Arc<Supervisor>,
        client: reqwest::Client,
        address: std::net::SocketAddr,
        server: tokio::task::JoinHandle<()>,
    }

    const WORKSPACE: &str = "workspace-1";
    const SLOT: &str = "agent-1";
    const TOKEN: &str = "1111111111111111111111111111111111111111111111111111111111111111";
    const HOME_IDENTITY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const BRIDGE: &str = r#"
        printf '%s\n' "$$" > "$HOME/process"
        while IFS= read -r packet; do
          case "$packet" in
            *'"method":"initialize"'*)
              printf '{"jsonrpc":"2.0","id":"cma-runtime-initialize","result":{"protocolVersion":%s,"agentCapabilities":{"loadSession":true}}}\n' "$1"
              ;;
            *'"method":"session/new"'*)
              printf 'created\n' >> "$HOME/conversation-effects"
              mkdir -p "$HOME/sessions"
              printf '{"payload":{"id":"conversation-1"}}\n' > "$HOME/sessions/conversation.jsonl"
              printf '{"jsonrpc":"2.0","id":"cma-runtime-session","result":{"sessionId":"conversation-1"}}\n'
              ;;
            *'"method":"session/load"'*'"sessionId":"conversation-1"'*)
              printf 'loaded\n' >> "$HOME/conversation-effects"
              printf '{"jsonrpc":"2.0","id":"cma-runtime-session","result":{}}\n'
              ;;
          esac
        done
    "#;

    impl SlotFixture {
        pub(crate) async fn new() -> Self {
            let directory =
                std::env::temp_dir().join(format!("cma-v4-slot-{}", uuid::Uuid::new_v4()));
            let mut config = RuntimeConfig::for_test(directory.join("home"));
            config.home_identity = Some(HOME_IDENTITY.into());
            let transfer = directory.join("transfer");
            config.checkpoint_root = transfer.join("cma-checkpoints");
            config
                .process_env
                .insert("TMPDIR".into(), transfer.to_str().unwrap().into());
            let workspace = config.home.join("project");
            for path in [&workspace, &config.state_root, &transfer] {
                std::fs::create_dir_all(path).unwrap();
            }
            let git = |args: &[&str]| {
                let output = std::process::Command::new("git")
                    .current_dir(&workspace)
                    .args(args)
                    .output()
                    .unwrap();
                assert!(
                    output.status.success(),
                    "{}",
                    String::from_utf8_lossy(&output.stderr)
                );
            };
            git(&["init"]);
            git(&[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "--allow-empty",
                "-m",
                "initial",
            ]);
            std::fs::write(workspace.join(".git/info/cma-workspace-id"), WORKSPACE).unwrap();
            let supervisor = Supervisor::start(config.clone(), SupervisorBoundary::default())
                .await
                .unwrap();
            *supervisor.phase.write().await = Phase::Credentialed;
            let auth = crate::control_auth::ControlAuth::from_token(TOKEN.into()).unwrap();
            let router = crate::link::router(supervisor.clone()).layer(
                axum::middleware::from_fn_with_state(auth, crate::control_auth::authenticate),
            );
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            Self {
                directory,
                config,
                supervisor,
                client: reqwest::Client::new(),
                address,
                server,
            }
        }

        fn request<T>(&self, fence: u64, origin: u64, request: T) -> FencedRequest<T> {
            FencedRequest::new_v4(fence, request, self.provenance(origin))
        }

        pub(crate) fn provenance(&self, origin: u64) -> MutationProvenance {
            MutationProvenance {
                originating_fence: origin,
                workspace_id: Some(WORKSPACE.into()),
                runtime: RuntimeIdentity {
                    sandbox_id: self.config.sandbox_id.clone(),
                    generation: self.config.generation,
                    home_identity: HOME_IDENTITY.into(),
                    boot_id: self.supervisor.boot_id().into(),
                },
            }
        }

        async fn post(&self, path: &str, body: &impl serde::Serialize) -> reqwest::Response {
            self.client
                .post(format!("http://{}{path}", self.address))
                .header("x-cma-runtime-token", TOKEN)
                .json(body)
                .send()
                .await
                .unwrap()
        }

        fn open(&self, fence: u64, key: char, protocol: &str) -> OpenAgentCompleteRequest {
            self.request(
                fence,
                fence,
                OpenAgentCompletePayload {
                    rt_op_id: key.to_string().repeat(64),
                    resources: AgentResourcePlan {
                        agent_id: AgentSlot::new(SLOT),
                        worktree: WorktreeTarget {
                            workspace: "project".into(),
                            name: SLOT.into(),
                        },
                        base: "HEAD".into(),
                        files: vec![HomeFile {
                            path: "profile".into(),
                            bytes: b"retained".to_vec(),
                        }],
                        symlinks: Vec::new(),
                        skills: Vec::new(),
                    },
                    launch: Self::launch(protocol),
                },
            )
        }

        fn launch(protocol: &str) -> AgentProcessPlan {
            AgentProcessPlan {
                program: "/bin/sh".into(),
                args: vec![
                    "-c".into(),
                    BRIDGE.into(),
                    "slot-fixture".into(),
                    protocol.into(),
                ],
                env: Default::default(),
            }
        }

        pub(crate) async fn opened(&self) -> OpenAgentCompleteResponse {
            self.post(OPEN_AGENT_COMPLETE_PATH, &self.open(1, 'a', "1"))
                .await
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap()
        }

        async fn stop(&self, fence: u64) {
            let request = ControlRequest::StopAgent(self.request(
                fence,
                fence,
                StopAgentPayload {
                    rt_op_id: format!("{fence:064x}"),
                    slot: AgentSlot::new(SLOT),
                },
            ));
            let response: ControlResponse = self
                .post("/runtime/control", &request)
                .await
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            let ControlResponse::StopAgent(receipt) = response else {
                panic!("expected Stop receipt");
            };
            assert_eq!(receipt.authority_fence, fence);
            assert_eq!(receipt.receipt.live_processes, 0);
        }
    }

    impl Drop for SlotFixture {
        fn drop(&mut self) {
            self.server.abort();
            std::fs::remove_dir_all(&self.directory).unwrap();
        }
    }

    #[tokio::test]
    async fn v4_slot_open_reply_loss_reuses_conversation_and_pid() {
        let fixture = SlotFixture::new().await;
        let request = fixture.open(1, 'a', "1");
        let response = fixture.post(OPEN_AGENT_COMPLETE_PATH, &request).await;
        assert!(response.status().is_success());
        drop(response);
        let home = fixture.config.agent_home(SLOT);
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

    #[tokio::test]
    async fn v4_slot_warm_adoption_reuses_process_and_transfers_attachment_key() {
        let fixture = SlotFixture::new().await;
        let opened = fixture.opened().await.receipt;
        let home = fixture.config.agent_home(SLOT);
        let pid = std::fs::read(home.join("process")).unwrap();
        let operation = "b".repeat(64);
        let request = ControlRequest::PrepareAgentResources(Box::new(fixture.request(
            2,
            2,
            PrepareAgentResourcesPayload {
                rt_op_id: operation.clone(),
                resources: fixture.open(2, 'b', "1").request.resources,
                conversation_id: opened.conversation_id.clone(),
                credential: CredentialPlan {
                    value: layer3_adapter::RuntimeCredential::new("fixture"),
                    custody_generation: Some(1),
                    github_route: None,
                },
                launch: SlotFixture::launch("1"),
            },
        )));
        let response: ControlResponse = fixture
            .post("/runtime/control", &request)
            .await
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let ControlResponse::PrepareAgentResources(receipt) = response else {
            panic!("expected prepared-adoption receipt");
        };
        assert_eq!(receipt.receipt.rt_op_id, operation);
        assert_eq!(receipt.receipt.conversation_id, opened.conversation_id);
        assert_eq!(std::fs::read(home.join("process")).unwrap(), pid);
        assert_eq!(
            std::fs::read(home.join("conversation-effects")).unwrap(),
            b"created\n"
        );
        let slot = &opened.resources.agent_id;
        assert_eq!(
            fixture
                .supervisor
                .slot_attachment_launch_key(slot, &operation)
                .await,
            Some(opened.rt_op_id.clone())
        );
        assert!(fixture
            .supervisor
            .slot_attachment_launch_key(slot, &opened.rt_op_id)
            .await
            .is_none());
        fixture.stop(3).await;
    }

    #[tokio::test]
    async fn v4_slot_bad_handshake_rolls_back_git_home_and_process() {
        let fixture = SlotFixture::new().await;
        let response = fixture
            .post(OPEN_AGENT_COMPLETE_PATH, &fixture.open(1, 'a', "7"))
            .await;
        assert!(!response.status().is_success());
        assert!(fixture.supervisor.bridge(SLOT).await.is_none());
        assert!(!fixture.config.agent_home(SLOT).exists());
        assert!(!fixture
            .config
            .home
            .join("project/.worktrees")
            .join(SLOT)
            .exists());
        assert_eq!(
            std::fs::read_dir(fixture.config.home.join("project/.git/worktrees"))
                .unwrap()
                .count(),
            0
        );
    }

    #[tokio::test]
    async fn v4_slot_retained_worktree_lookup_checks_registered_incarnation() {
        let fixture = SlotFixture::new().await;
        let opened = fixture.opened().await.receipt;
        fixture.stop(2).await;
        let matches = |operation: &str| {
            crate::worktree::matches_retained_incarnation(
                &fixture.config.home,
                "project",
                SLOT,
                operation,
            )
        };
        assert!(matches(&opened.rt_op_id).unwrap());
        assert!(!matches(&"e".repeat(64)).unwrap());
        let tree = PathBuf::from(opened.resources.worktree_path);
        std::fs::rename(&tree, tree.with_extension("previous")).unwrap();
        assert!(!matches(&opened.rt_op_id).unwrap());
        std::fs::create_dir(&tree).unwrap();
        assert_eq!(
            matches(&opened.rt_op_id).unwrap_err().code,
            "worktree_incarnation_unconfirmed"
        );
    }

    #[tokio::test]
    async fn v4_slot_restart_loads_exact_conversation() {
        let fixture = SlotFixture::new().await;
        let opened = fixture.opened().await.receipt;
        fixture.stop(2).await;
        let request = ControlRequest::RestartAgent(fixture.request(
            3,
            3,
            RestartAgentPayload {
                rt_op_id: "c".repeat(64),
                agent: ReopenAgent {
                    agent_id: opened.resources.agent_id,
                    conversation_id: opened.conversation_id.clone(),
                    cwd: opened.resources.worktree_path,
                    home: opened.resources.home,
                    launch: SlotFixture::launch("1"),
                },
            },
        ));
        let response: ControlResponse = fixture
            .post("/runtime/control", &request)
            .await
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let ControlResponse::RestartAgent(receipt) = response else {
            panic!("expected Restart receipt");
        };
        assert_eq!(
            receipt.receipt.reopened.conversation_id,
            opened.conversation_id
        );
        let marker = fixture.config.agent_home(SLOT).join("conversation-effects");
        assert_eq!(std::fs::read(marker).unwrap(), b"created\nloaded\n");
        fixture.stop(4).await;
    }

    #[tokio::test]
    async fn v4_slot_adoption_resumes_after_home_exchange() {
        use super::super::super::agent::receipts::{DirectoryIdentity, HomeAdoption, SlotBinding};

        let fixture = SlotFixture::new().await;
        let opened = fixture.opened().await.receipt;
        fixture.stop(2).await;
        let mut plan = fixture.open(3, 'c', "1").request.resources;
        plan.files[0].bytes = b"adopted".to_vec();
        let operation = "c".repeat(64);
        let slot = &plan.agent_id;
        let home = fixture.config.agent_home(SLOT);
        let stage = crate::agent_home::staging_path(&fixture.config, SLOT, &operation);
        std::fs::create_dir(&stage).unwrap();
        std::fs::write(stage.join("profile"), b"adopted").unwrap();
        crate::conversation::stage_retained(&home, &stage, &opened.conversation_id.0).unwrap();
        let mut binding = SlotBinding::read(&fixture.config, slot).unwrap().unwrap();
        binding.home_adoption = Some(HomeAdoption {
            operation: operation.clone(),
            replacement: DirectoryIdentity::inspect(&stage).unwrap().unwrap(),
            plan_digest: super::super::super::agent_resources::slot_home_plan(
                &operation,
                plan.clone(),
            )
            .request_sha256,
        });
        binding.write(&fixture.config).unwrap();
        let temporary = stage.with_extension("exchange");
        std::fs::rename(&home, &temporary).unwrap();
        std::fs::rename(&stage, &home).unwrap();
        std::fs::rename(&temporary, &stage).unwrap();

        let adoption = ControlRequest::PrepareAgentResources(Box::new(fixture.request(
            3,
            3,
            PrepareAgentResourcesPayload {
                rt_op_id: operation.clone(),
                resources: plan,
                conversation_id: opened.conversation_id.clone(),
                credential: CredentialPlan {
                    value: layer3_adapter::RuntimeCredential::new("fixture"),
                    custody_generation: Some(1),
                    github_route: None,
                },
                launch: SlotFixture::launch("1"),
            },
        )));
        let response: ControlResponse = fixture
            .post("/runtime/control", &adoption)
            .await
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let ControlResponse::PrepareAgentResources(receipt) = response else {
            panic!("expected prepared-adoption receipt");
        };
        assert_eq!(receipt.receipt.rt_op_id, operation);
        assert_eq!(receipt.receipt.conversation_id, opened.conversation_id);
        assert_eq!(std::fs::read(home.join("profile")).unwrap(), b"adopted");
        assert_eq!(
            std::fs::read(home.join("conversation-effects")).unwrap(),
            b"loaded\n"
        );
        assert!(!stage.exists());
        fixture.stop(4).await;
    }

    #[tokio::test]
    async fn v4_slot_purge_half_created_never_opens_conversation() {
        use super::super::super::agent::receipts::{DirectoryIdentity, SlotBinding};

        let fixture = SlotFixture::new().await;
        let open = fixture.open(1, 'a', "1").request;
        let slot = open.resources.agent_id;
        let target = open.resources.worktree;
        let home = fixture.config.agent_home(SLOT);
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("partial"), b"incomplete work").unwrap();
        let binding = SlotBinding {
            slot: slot.clone(),
            workspace: WORKSPACE.into(),
            worktree: target.clone(),
            operation: open.rt_op_id,
            resources: None,
            home_identity: DirectoryIdentity::inspect(&home).unwrap(),
            home_plan_digest: None,
            home_adoption: None,
            worktree_identity: None,
            registration: None,
            conversation: None,
            writer: None,
        };
        binding.write(&fixture.config).unwrap();
        let purge = fixture.request(
            2,
            2,
            PurgeAgentSlotPayload {
                rt_op_id: "b".repeat(64),
                slot,
                worktree: Some(target),
            },
        );
        for _ in 0..2 {
            let receipt: PurgeAgentSlotResponse = fixture
                .post("/runtime/agents/agent-1/purge", &purge)
                .await
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(receipt.authority_fence, 2);
            assert_eq!(receipt.receipt.rt_op_id, purge.request.rt_op_id);
        }
        assert!(fixture.supervisor.bridge(SLOT).await.is_none());
        assert!(!home.exists());
    }

    #[tokio::test]
    async fn v4_slot_stale_purge_cannot_remove_newer_incarnation() {
        let fixture = SlotFixture::new().await;
        let opened = fixture.opened().await.receipt;
        fixture.stop(2).await;
        let restart = ControlRequest::RestartAgent(fixture.request(
            3,
            3,
            RestartAgentPayload {
                rt_op_id: "c".repeat(64),
                agent: ReopenAgent {
                    agent_id: opened.resources.agent_id.clone(),
                    conversation_id: opened.conversation_id,
                    cwd: opened.resources.worktree_path.clone(),
                    home: opened.resources.home,
                    launch: SlotFixture::launch("1"),
                },
            },
        ));
        fixture
            .post("/runtime/control", &restart)
            .await
            .error_for_status()
            .unwrap();
        let home = fixture.config.agent_home(SLOT);
        let process = std::fs::read(home.join("process")).unwrap();
        let stale = fixture.request(
            2,
            2,
            PurgeAgentSlotPayload {
                rt_op_id: "b".repeat(64),
                slot: opened.resources.agent_id,
                worktree: Some(WorktreeTarget {
                    workspace: "project".into(),
                    name: SLOT.into(),
                }),
            },
        );
        let response = fixture.post("/runtime/agents/agent-1/purge", &stale).await;
        assert_eq!(response.status(), reqwest::StatusCode::CONFLICT);
        assert_eq!(
            response.json::<MutationRefusal>().await.unwrap(),
            MutationRefusal::StaleFence { current_fence: 3 }
        );
        assert_eq!(std::fs::read(home.join("process")).unwrap(), process);
        assert!(std::path::Path::new(&opened.resources.worktree_path).is_dir());
        fixture.stop(4).await;
    }
}

impl Supervisor {
    pub(crate) async fn opened_slot_fixture() -> v4_slots::SlotFixture {
        let fixture = v4_slots::SlotFixture::new().await;
        fixture.opened().await;
        fixture
    }
}
