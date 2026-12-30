use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use super::super::*;
use crate::test_markers::wait_for_pids;

pub(crate) mod v4_slots {
    use super::*;
    use cma_runtime_wire::agent::HomeFile;
    use cma_runtime_wire::wire::v4::*;
    use cma_runtime_wire::wire::FencedRequest;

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
            worktree_successor_tests::serve_slot_fixture(directory, config, supervisor).await
        }

        pub(in crate::supervisor) fn request<T>(
            &self,
            fence: u64,
            origin: u64,
            request: T,
        ) -> FencedRequest<T> {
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

        pub(in crate::supervisor) async fn post(
            &self,
            path: &str,
            body: &impl serde::Serialize,
        ) -> reqwest::Response {
            self.client
                .post(format!("http://{}{path}", self.address))
                .header("x-cma-runtime-token", TOKEN)
                .json(body)
                .send()
                .await
                .unwrap()
        }

        pub(in crate::supervisor) fn open(
            &self,
            fence: u64,
            key: char,
            protocol: &str,
        ) -> OpenAgentCompleteRequest {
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
            self.open_at(1).await
        }

        pub(crate) async fn open_at(&self, fence: u64) -> OpenAgentCompleteResponse {
            self.post(OPEN_AGENT_COMPLETE_PATH, &self.open(fence, 'a', "1"))
                .await
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap()
        }

        pub(crate) async fn bootstrap(&self) {
            *self.supervisor.phase.write().await = Phase::Provisioned;
            let provenance = MutationProvenance {
                workspace_id: None,
                ..self.provenance(1)
            };
            let payload = serde_json::json!({
                "rt_op_id": "0".repeat(64),
                "credential": {"value":"fixture-only", "custody_generation":1},
                "install": {"commands":[], "timeout_s":5, "total_timeout_s":10, "output_limit":1024},
                "default_workspace": {"workspace_id":"default_id", "name":"default-project",
                    "source":{"type":"init"}, "clone_depth":1}
            });
            let response = self
                .post(
                    BOOTSTRAP_RUNTIME_PATH,
                    &FencedRequest::new_v4(1, payload, provenance),
                )
                .await;
            let status = response.status();
            assert!(
                status.is_success(),
                "{status}: {}",
                response.text().await.unwrap()
            );
        }

        async fn output_stream(&self) -> uuid::Uuid {
            let bridge = self.supervisor.bridge(SLOT).await.unwrap();
            bridge.retained_output.stream_id()
        }

        fn stop_request(&self, fence: u64) -> ControlRequest {
            ControlRequest::StopAgent(self.request(
                fence,
                fence,
                StopAgentPayload {
                    rt_op_id: format!("{fence:064x}"),
                    slot: AgentSlot::new(SLOT),
                },
            ))
        }

        pub(in crate::supervisor) async fn stop(&self, fence: u64) {
            let request = self.stop_request(fence);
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
            if !self.directory.as_os_str().is_empty() {
                std::fs::remove_dir_all(&self.directory).unwrap();
            }
        }
    }

    #[tokio::test]
    async fn v4_slot_warm_adoption_reuses_process_and_transfers_attachment_key() {
        let fixture = SlotFixture::new().await;
        let opened = fixture.opened().await.receipt;
        let original_stream = fixture.output_stream().await;
        let home = fixture.config.agent_home(SLOT);
        let process = home.join("process");
        let pid = wait_for_pids::<1>(&process, Duration::from_secs(5)).await;
        let operation = "b".repeat(64);
        let request = ControlRequest::PrepareAgentResources(Box::new(fixture.request(
            2,
            2,
            PrepareAgentResourcesPayload {
                rt_op_id: operation.clone(),
                resources: fixture.open(2, 'b', "1").request.resources,
                conversation_id: opened.conversation_id.clone(),
                credential: CredentialPlan {
                    value: cma_runtime_wire::runtime::RuntimeCredential::new("fixture"),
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
        assert_eq!(receipt.receipt.output_stream_id, original_stream);
        assert_eq!(wait_for_pids(&process, Duration::from_secs(5)).await, pid);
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
            home_identity: DirectoryIdentity::inspect(&fixture.config.home, &home).unwrap(),
            home_plan_digest: None,
            home_adoption: None,
            worktree_identity: None,
            worktree_stage_attempt: 0,
            worktree_conflict_cleanup: false,
            checkout_refusal: None,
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
        assert!(!home.parent().unwrap().exists());
    }

    #[tokio::test]
    async fn v4_slot_purge_removes_empty_slot_directory() {
        let fixture = SlotFixture::new().await;
        let opened = fixture.opened().await.receipt;
        let home = fixture.config.agent_home(SLOT);
        let slot_dir = home.parent().unwrap().to_path_buf();
        assert!(slot_dir.is_dir());
        let purge = fixture.request(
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
        assert!(!home.exists());
        assert!(!slot_dir.exists());
    }

    #[tokio::test]
    async fn v4_slot_open_reply_loss_reuses_conversation_and_pid() {
        let fixture = Supervisor::slot_fixture().await;
        let request = fixture.open(1, 'a', "1");
        let response = fixture.post(OPEN_AGENT_COMPLETE_PATH, &request).await;
        assert!(response.status().is_success());
        drop(response);
        let home = fixture.supervisor.config.agent_home(SLOT);
        let process_file = home.join("process");
        let process = wait_for_pids::<1>(&process_file, Duration::from_secs(5)).await;
        let cwd = fixture
            .supervisor
            .config
            .home
            .join("project/.worktrees/agent-1");
        let advanced = std::process::Command::new("git")
            .current_dir(cwd)
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "--allow-empty",
                "-m",
                "advance live Worktree",
            ])
            .output()
            .unwrap();
        assert!(advanced.status.success(), "{advanced:?}");
        let replay = fixture.opened().await;
        assert_eq!(replay.authority_fence, 1);
        assert_eq!(replay.receipt.rt_op_id, request.request.rt_op_id);
        assert_eq!(
            replay.receipt.conversation_id,
            cma_runtime_wire::ConversationId::new("conversation-1")
        );
        assert_eq!(
            wait_for_pids(&process_file, Duration::from_secs(5)).await,
            process
        );
        assert_eq!(
            std::fs::read(home.join("conversation-effects")).unwrap(),
            b"created\n"
        );
        fixture.stop(2).await;
    }

    mod checkout_refusal_tests {
        include!("supervisor_worktree_checkout_refusal_tests.rs");
    }

    mod worktree_successor_tests {
        include!("supervisor_worktree_successor_tests.rs");
    }

    #[cfg(target_os = "linux")]
    mod slot_custodian_tests {
        include!("supervisor_slot_custodian_tests.rs");
    }
}

impl Supervisor {
    pub(in crate::supervisor) async fn slot_fixture() -> v4_slots::SlotFixture {
        v4_slots::SlotFixture::new().await
    }

    pub(crate) async fn opened_slot_fixture() -> v4_slots::SlotFixture {
        let fixture = Self::slot_fixture().await;
        fixture.opened().await;
        fixture
    }

    pub(crate) async fn bootstrapped_slot_fixture() -> v4_slots::SlotFixture {
        let fixture = Self::slot_fixture().await;
        fixture.bootstrap().await;
        fixture.open_at(2).await;
        fixture
    }
}
