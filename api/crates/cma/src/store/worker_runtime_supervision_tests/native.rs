//! Real executable fixture, addressed through the production hosted transport.
use super::*;
use layer2_core::operation_keys::DeterministicKeyTree;
use layer3_adapter::hosted::{
    HostedAgentOpenSettings, HostedControlTransport, HostedMutation, HostedMutationReceipt,
    ProviderHostedControlTransport,
};
use layer3_adapter::wire::{v4, FencedRequest, RequestFrame, ResponseFrame};
use layer3_adapter::{
    AgentSlot, HomeFile, RuntimeCredential, RuntimeHandle, RuntimeStatus, RuntimeStatusRequest,
    WorkspaceSource,
};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, BufReader};

const FENCE: u64 = 1;
const WORKSPACE: &str = "workspace_proof";

pub(super) struct Native {
    child: tokio::process::Child,
    pub manifest: serde_json::Value,
    pub transport: ProviderHostedControlTransport,
    pub handle: RuntimeHandle,
    pub channel: layer3_adapter::ConversationChannel,
    pub updates: tokio::sync::mpsc::Receiver<layer3_adapter::ConversationUpdate>,
    pub cwd: PathBuf,
    pub agent_home: PathBuf,
    runtime: v4::RuntimeIdentity,
    slot: AgentSlot,
}

impl Native {
    pub async fn start() -> Self {
        tokio::time::timeout(Duration::from_secs(60), Self::start_inner())
            .await
            .expect("native setup deadline")
    }

    async fn start_inner() -> Self {
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../.github/scripts/worker-runtime-fixture.mjs");
        let mut command = tokio::process::Command::new("node");
        command
            .arg(script)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap());
        for key in [
            "CMA_CODEX_TEST_BINARY",
            "CMA_ACP_TEST_BRIDGE",
            "CMA_TEST_RUNTIME_BINARY",
            "CMA_SUPERVISION_EVIDENCE_DIR",
        ] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(false)
            .spawn()
            .unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        tokio::time::timeout(Duration::from_secs(40), stdout.read_line(&mut line))
            .await
            .unwrap()
            .unwrap();
        let manifest: serde_json::Value =
            serde_json::from_str(&line).expect("native fixture started");
        println!("native runtime evidence: {}", manifest["root"]);
        let transport = ProviderHostedControlTransport::for_retained_opensandbox(
            layer3_adapter::provider::SandboxClient::new(
                manifest["origin"].as_str().unwrap(),
                "loopback-supervision-provider",
            ),
        )
        .unwrap();
        let handle = RuntimeHandle::new("runtime-proof");
        let runtime: v4::RuntimeIdentity =
            serde_json::from_value(manifest["runtime_identity"].clone()).expect("runtime identity");
        transport
            .bind_runtime(&handle, &runtime.sandbox_id)
            .await
            .unwrap();
        let bootstrap = HostedMutation::Bootstrap(FencedRequest::new_v4(
            FENCE,
            v4::BootstrapRuntimePayload {
                rt_op_id: operation_key(&runtime.sandbox_id, "bootstrap_runtime"),
                credential: v4::CredentialPlan {
                    github_public_only: false,
                    value: RuntimeCredential::new("loopback-supervision-credential"),
                    custody_generation: Some(1),
                    github_route: None,
                },
                install: v4::CommandPlan {
                    commands: vec![],
                    timeout_seconds: 5,
                    total_timeout_seconds: 5,
                    output_limit_bytes: 4096,
                },
                default_workspace: v4::WorkspacePlan {
                    workspace_id: WORKSPACE.into(),
                    name: "project".into(),
                    source: WorkspaceSource::Init,
                    clone_depth: 1,
                    repository_connection_id: None,
                },
            },
            provenance(&runtime, None),
        ));
        let receipt = transport
            .exchange_mutation(&handle, &bootstrap)
            .await
            .unwrap();
        let HostedMutationReceipt::Bootstrap(bootstrap) = receipt else {
            panic!("{receipt:?}")
        };
        let config = format!("model = \"gpt-6\"\nmodel_provider = \"cma_test\"\nweb_search = \"disabled\"\napproval_policy = \"never\"\nsandbox_mode = \"danger-full-access\"\n[model_providers.cma_test]\nname = \"Supervision proof\"\nbase_url = \"{}/v1\"\nwire_api = \"responses\"\nrequires_openai_auth = false\n", manifest["origin"].as_str().unwrap());
        let slot = AgentSlot::new("agt_commands");
        let home = Path::new(manifest["home"].as_str().unwrap())
            .join(".cma/agents")
            .join(slot.as_str())
            .join("home");
        let open = HostedMutation::OpenComplete(FencedRequest::new_v4(
            FENCE,
            v4::OpenAgentCompletePayload {
                rt_op_id: operation_key(slot.as_str(), "open_agent_complete"),
                resources: v4::AgentResourcePlan {
                    agent_id: slot.clone(),
                    worktree: v4::WorktreeTarget {
                        workspace: bootstrap.receipt.default_workspace.name,
                        name: "main".into(),
                    },
                    base: bootstrap.receipt.default_workspace.resolved_commit,
                    files: vec![HomeFile {
                        path: "config.toml".into(),
                        bytes: config.into_bytes(),
                    }],
                    symlinks: vec![],
                    skills: vec![],
                },
                launch: v4::AgentProcessPlan {
                    program: manifest["node"].as_str().unwrap().into(),
                    args: vec![manifest["bridge"].as_str().unwrap().into()],
                    env: [("CODEX_HOME".into(), home.to_str().unwrap().into())].into(),
                },
            },
            provenance(&runtime, Some(WORKSPACE)),
        ));
        let receipt = transport.exchange_mutation(&handle, &open).await.unwrap();
        let HostedMutationReceipt::OpenComplete(opened) = receipt else {
            panic!("{receipt:?}")
        };
        assert_eq!(Path::new(&opened.receipt.resources.home), home);
        let settings = HostedAgentOpenSettings {
            coordinated_ingress: false,
            retained_json: false,
            bounded_raw_output: false,
            bounded_permission_state: false,
            output_json_budget: false,
            shared_runtime_output: false,
            already_initialized_error: Some(
                serde_json::json!({"code":-32603,"message":"Internal error","data":{"details":"Already initialized"}}),
            ),
            open_completion: Some(layer3_adapter::hosted::HostedOpenCompletionProtocol::V1),
            context_refresh: None,
            permission_mode: Some("agent-full-access".into()),
            // The loopback model explicitly requires no OpenAI account.
            own_credential: false,
            channel_tool: None,
            provider_tool: None,
            access_tool: None,
            recovered_prompt: None,
            recovered_context_sequence: None,
        };
        let (sender, updates) = tokio::sync::mpsc::channel(256);
        let channel = transport
            .attach_agent(
                &handle,
                &opened.receipt.resources.agent_id,
                opened.authority_fence,
                opened.receipt.conversation_id.0.as_ref(),
                &opened.receipt.resources.worktree_path,
                settings,
                sender,
            )
            .await
            .unwrap();
        Self {
            child,
            manifest,
            transport,
            handle,
            channel,
            updates,
            cwd: opened.receipt.resources.worktree_path.into(),
            agent_home: opened.receipt.resources.home.into(),
            runtime,
            slot,
        }
    }

    pub async fn state(&self) -> serde_json::Value {
        let state: serde_json::Value = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap()
            .get(format!(
                "{}/proof/state",
                self.manifest["origin"].as_str().unwrap()
            ))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(state["error"].is_null(), "{state}");
        state
    }

    pub async fn release(&self, part: &str) {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap()
            .get(format!(
                "{}/proof/release-{part}",
                self.manifest["origin"].as_str().unwrap()
            ))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
    }

    pub async fn status(&self) -> RuntimeStatus {
        let response = self
            .transport
            .exchange(
                &self.handle,
                RequestFrame::RuntimeStatus(RuntimeStatusRequest {
                    sandbox_id: self.runtime.sandbox_id.clone(),
                    generation: self.runtime.generation,
                    home_identity: self.runtime.home_identity.clone(),
                }),
            )
            .await
            .unwrap();
        let ResponseFrame::RuntimeStatus(status) = response else {
            panic!("{response:?}")
        };
        status
    }

    pub async fn close(mut self) {
        let stop = HostedMutation::Stop(FencedRequest::new_v4(
            FENCE,
            v4::StopAgentPayload {
                rt_op_id: operation_key(self.slot.as_str(), "stop_agent"),
                slot: self.slot.clone(),
            },
            provenance(&self.runtime, Some(WORKSPACE)),
        ));
        let closed = tokio::time::timeout(
            Duration::from_secs(5),
            self.transport.exchange_mutation(&self.handle, &stop),
        )
        .await;
        let _ = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap()
            .get(format!(
                "{}/proof/stop",
                self.manifest["origin"].as_str().unwrap()
            ))
            .send()
            .await;
        self.child.stdin.take();
        let exited = tokio::time::timeout(Duration::from_secs(10), self.child.wait()).await;
        let Ok(Ok(HostedMutationReceipt::Stop(stopped))) = closed else {
            panic!("stop agent: {closed:?}")
        };
        assert_eq!(stopped.receipt.live_processes, 0);
        assert!(exited.unwrap().unwrap().success());
    }
}

fn provenance(runtime: &v4::RuntimeIdentity, workspace_id: Option<&str>) -> v4::MutationProvenance {
    v4::MutationProvenance {
        originating_fence: FENCE,
        runtime: runtime.clone(),
        workspace_id: workspace_id.map(str::to_owned),
    }
}

fn operation_key(resource_id: &str, action: &str) -> String {
    DeterministicKeyTree::new(resource_id, "supervision-proof", FENCE)
        .supervisor_operation_key(action)
        .to_string()
}

impl Drop for Native {
    fn drop(&mut self) {
        // EOF asks the fixture to close its runtime and release only its own work.
        self.child.stdin.take();
    }
}
