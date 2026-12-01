use super::*;

pub(super) fn cleanup(config: &RuntimeConfig) {
    let _ = std::fs::remove_dir_all(&config.home);
    let _ = std::fs::remove_dir_all(&config.checkpoint_root);
    let _ = std::fs::remove_dir_all(&config.state_root);
}

pub(in crate::supervisor) fn fenced_v4<T>(
    supervisor: &Supervisor,
    fence: u64,
    origin: u64,
    workspace: Option<&str>,
    payload: T,
) -> FencedRequest<T> {
    use layer3_adapter::wire::v4::{MutationProvenance, RuntimeIdentity};
    FencedRequest::new_v4(
        fence,
        payload,
        MutationProvenance {
            originating_fence: origin,
            workspace_id: workspace.map(str::to_owned),
            runtime: RuntimeIdentity {
                sandbox_id: supervisor.config.sandbox_id.clone(),
                generation: supervisor.config.generation,
                home_identity: supervisor.config.home_identity.clone().unwrap(),
                boot_id: supervisor.boot_id().into(),
            },
        },
    )
}

pub(in crate::supervisor) async fn submit(
    supervisor: &Arc<Supervisor>,
    path: &str,
    request: &impl serde::Serialize,
) -> (axum::http::StatusCode, serde_json::Value) {
    use axum::body::{to_bytes, Body};
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt as _;

    let response = crate::link::router(Arc::clone(supervisor))
        .oneshot(
            Request::post(path)
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(request).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    let value = serde_json::from_slice(&bytes).unwrap_or_else(|_| {
        assert_ne!(status, StatusCode::OK);
        serde_json::Value::Null
    });
    (status, value)
}

pub(in crate::supervisor) fn receipt<T: serde::de::DeserializeOwned>(
    (status, body): (axum::http::StatusCode, serde_json::Value),
) -> T {
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    serde_json::from_value(body).unwrap()
}

pub(in crate::supervisor) fn commands() -> layer3_adapter::wire::v4::CommandPlan {
    layer3_adapter::wire::v4::CommandPlan {
        commands: Vec::new(),
        timeout_seconds: 5,
        total_timeout_seconds: 10,
        output_limit_bytes: 1024,
    }
}

pub(in crate::supervisor) fn workspace_plan(
    id: &str,
    name: &str,
) -> layer3_adapter::wire::v4::WorkspacePlan {
    layer3_adapter::wire::v4::WorkspacePlan {
        workspace_id: id.into(),
        name: name.into(),
        source: WorkspaceSource::Init,
        clone_depth: 1,
        repository_connection_id: None,
    }
}

pub(in crate::supervisor) fn test_credential() -> layer3_adapter::wire::v4::CredentialPlan {
    layer3_adapter::wire::v4::CredentialPlan {
        value: RuntimeCredential::new("synthetic"),
        custody_generation: Some(1),
        github_route: None,
    }
}

pub(super) const SLOT: &str = "agent-1";
pub(super) const WORKSPACE: &str = "workspace-indexed";
pub(super) const PROJECT: &str = "project";
pub(super) const PURGE: &str = "/runtime/agents/agent-1/purge";

pub(in crate::supervisor) fn retained_config(root: &std::path::Path) -> RuntimeConfig {
    let mut config = RuntimeConfig::for_test(root.join("home"));
    let transfer = root.join("transfer");
    config.home_identity = Some("a".repeat(43));
    config.checkpoint_root = transfer.join("cma-checkpoints");
    config
        .process_env
        .insert("TMPDIR".into(), transfer.to_str().unwrap().into());
    for path in [&config.home, &config.state_root, &transfer] {
        std::fs::create_dir_all(path).unwrap();
    }
    config
}

pub(in crate::supervisor) async fn restart_after_ledger_release(
    supervisor: Arc<Supervisor>,
) -> Arc<Supervisor> {
    use std::time::Duration;

    let config = supervisor.config.clone();
    drop(supervisor);
    // The old SQLite worker releases writer custody after closing its connection.
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match Supervisor::start(config.clone(), SupervisorBoundary::default()).await {
                Err(error) if error.code == "mutation_ledger_writer_held" => {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                result => return result.unwrap(),
            }
        }
    })
    .await
    .expect("the previous runtime ledger writer released custody")
}

pub(super) struct RuntimeFixture {
    pub(super) config: RuntimeConfig,
    root: std::path::PathBuf,
}

impl RuntimeFixture {
    pub(super) fn new() -> Self {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("cma-indexed-runtime-{}", uuid::Uuid::new_v4()));
        let config = retained_config(&root);
        Self { config, root }
    }

    pub(super) async fn start(&self) -> Arc<Supervisor> {
        Supervisor::start(self.config.clone(), SupervisorBoundary::default())
            .await
            .unwrap()
    }

    pub(super) async fn provision(&self) -> (Arc<Supervisor>, String) {
        use layer3_adapter::wire::v4::*;

        let supervisor = self.start().await;
        let request = fenced_v4(
            &supervisor,
            1,
            1,
            None,
            BootstrapRuntimePayload {
                rt_op_id: id(1),
                credential: test_credential(),
                install: commands(),
                default_workspace: workspace_plan(WORKSPACE, PROJECT),
            },
        );
        let reply: BootstrapRuntimeResponse =
            receipt(submit(&supervisor, BOOTSTRAP_RUNTIME_PATH, &request).await);
        layer3_adapter::runtime_bootstrap::validate_bootstrap_receipt_for_home(
            &request,
            &reply,
            &self.config.home,
        )
        .unwrap();
        (supervisor, reply.receipt.default_workspace.resolved_commit)
    }

    pub(super) fn assert_slot_absent(&self) {
        assert!(!crate::worktree::expected_path(&self.config.home, PROJECT, SLOT).exists());
        assert!(!self.config.agent_home(SLOT).exists());
    }
}

impl Drop for RuntimeFixture {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).unwrap();
    }
}

pub(super) fn id(number: u64) -> String {
    format!("{number:064x}")
}

pub(super) fn open_payload(
    number: u64,
    base: String,
) -> layer3_adapter::wire::v4::OpenAgentCompletePayload {
    use layer3_adapter::wire::v4::*;

    OpenAgentCompletePayload {
        rt_op_id: id(number),
        resources: AgentResourcePlan {
            agent_id: AgentSlot::new(SLOT),
            worktree: WorktreeTarget {
                workspace: PROJECT.into(),
                name: SLOT.into(),
            },
            base,
            files: vec![HomeFile {
                path: "config.toml".into(),
                bytes: b"retained configuration".to_vec(),
            }],
            symlinks: Vec::new(),
            skills: Vec::new(),
        },
        launch: AgentProcessPlan {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                r#"
printf 'spawn\n' >> "$HOME/spawned"
while IFS= read -r request; do
    case "$request" in
        *session/new*)
            mkdir -p "$HOME/sessions" || exit 16
            printf '%s\n' '{"payload":{"id":"test-conversation"}}' > "$HOME/sessions/retained.jsonl" || exit 17
            result='{"sessionId":"test-conversation"}' ;;
        *session/load*) result='{}' ;;
        *) result='{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}' ;;
    esac
    id=$(printf '%s\n' "$request" | sed -n 's/.*"id":[[:space:]]*\("[^"]*"\|[0-9][0-9]*\).*/\1/p')
    printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
done
"#
                .into(),
            ],
            env: Default::default(),
        },
    }
}

pub(super) async fn slot_request(
    supervisor: &Arc<Supervisor>,
    path: &str,
    fence: u64,
    origin: u64,
    payload: impl serde::Serialize,
) -> (axum::http::StatusCode, serde_json::Value) {
    submit(
        supervisor,
        path,
        &fenced_v4(supervisor, fence, origin, Some(WORKSPACE), payload),
    )
    .await
}

pub(super) async fn purge_slot(
    supervisor: &Arc<Supervisor>,
    fence: u64,
    origin: u64,
    number: u64,
) -> layer3_adapter::wire::v4::PurgeAgentSlotResponse {
    use layer3_adapter::wire::v4::{PurgeAgentSlotPayload, WorktreeTarget};

    receipt(
        slot_request(
            supervisor,
            PURGE,
            fence,
            origin,
            PurgeAgentSlotPayload {
                rt_op_id: id(number),
                slot: AgentSlot::new(SLOT),
                worktree: Some(WorktreeTarget {
                    workspace: PROJECT.into(),
                    name: SLOT.into(),
                }),
            },
        )
        .await,
    )
}
