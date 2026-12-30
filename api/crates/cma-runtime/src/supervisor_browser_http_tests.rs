use super::*;
use crate::supervisor::indexed_tests::fixture::{
    commands, fenced_v4, receipt, retained_config, submit, test_credential, workspace_plan,
};
use cma_runtime_wire::agent::AgentSlot;
use cma_runtime_wire::wire::v4::{
    AgentProcessPlan, AgentResourcePlan, BootstrapRuntimePayload, BootstrapRuntimeResponse,
    OpenAgentCompletePayload, OpenAgentCompleteResponse, WorktreeTarget, BOOTSTRAP_RUNTIME_PATH,
    OPEN_AGENT_COMPLETE_PATH,
};
use std::{collections::BTreeMap, time::Duration};

#[tokio::test]
#[ignore = "requires explicit real Chrome and pinned bridge paths"]
async fn real_browser_enablement_survives_cancelled_http_observation_without_resetting_context() {
    let binary = std::env::var("CMA_BROWSER_BINARY").expect("explicit real browser required");
    let bridge = std::env::var("CMA_ACP_TEST_BRIDGE").expect("explicit pinned bridge required");
    let provider =
        std::env::var("CMA_CODEX_TEST_BINARY").expect("explicit pinned native provider required");
    let fixture = FilesystemFixture(
        std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("cma-browser-http-{}", uuid::Uuid::new_v4())),
    );
    let mut config = retained_config(&fixture.0);
    config
        .process_env
        .insert("CMA_BROWSER_BINARY".into(), binary);
    config
        .process_env
        .insert("PATH".into(), std::env::var("PATH").unwrap());
    let supervisor = Supervisor::start(config, SupervisorBoundary::default())
        .await
        .unwrap();
    let bootstrap = fenced_v4(
        &supervisor,
        1,
        1,
        None,
        BootstrapRuntimePayload {
            rt_op_id: format!("{:064x}", 1),
            credential: test_credential(),
            install: commands(),
            default_workspace: workspace_plan("wks_browser", "browser-project"),
        },
    );
    let bootstrapped: BootstrapRuntimeResponse =
        receipt(submit(&supervisor, BOOTSTRAP_RUNTIME_PATH, &bootstrap).await);
    cma_runtime_wire::runtime_bootstrap::validate_bootstrap_receipt_for_home(
        &bootstrap,
        &bootstrapped,
        &supervisor.config.home,
    )
    .unwrap();
    let workspace = bootstrapped.receipt.default_workspace;
    let open = fenced_v4(
        &supervisor,
        1,
        1,
        Some(&workspace.workspace_id),
        OpenAgentCompletePayload {
            rt_op_id: format!("{:064x}", 2),
            resources: AgentResourcePlan {
                agent_id: AgentSlot::new("browser-agent"),
                worktree: WorktreeTarget {
                    workspace: "browser-project".into(),
                    name: "browser-agent".into(),
                },
                base: workspace.resolved_commit,
                files: Vec::new(),
                symlinks: Vec::new(),
                skills: Vec::new(),
            },
            launch: AgentProcessPlan {
                program: "node".into(),
                args: vec![bridge],
                env: BTreeMap::from([("CODEX_PATH".into(), provider)]),
            },
        },
    );
    let opened: OpenAgentCompleteResponse =
        receipt(submit(&supervisor, OPEN_AGENT_COMPLETE_PATH, &open).await);
    assert_eq!(opened.receipt.resources.agent_id.as_str(), "browser-agent");
    let router = crate::link::router(Arc::clone(&supervisor));
    let mut request = json!({"t":"browser", "sandbox_id":"sandbox-test", "runtime_generation":1,
        "boot_id":supervisor.boot_id, "agent_id":"browser-agent", "operation":"enable"});
    assert!(tokio::time::timeout(
        Duration::from_millis(20),
        exchange(&router, request.clone())
    )
    .await
    .is_err());
    request["operation"] = json!("observe");
    request["observer"] = json!("reconnected-observer");
    let recovered = exchange(&router, request.clone()).await;
    let mut disconnected = request.clone();
    disconnected["operation"] = json!("release");
    let released = exchange(&router, disconnected).await;
    let observed_again = exchange(&router, request.clone()).await;
    let acquired = exchange(&router, json!({"t":"browser_control", "sandbox_id":"sandbox-test", "runtime_generation":1,
        "boot_id":supervisor.boot_id, "agent_id":"browser-agent", "context_id":recovered["observation"]["context_id"],
        "actor":"owner-proof", "client_id":"http-proof", "command":"acquire", "expected_revision":0,
        "operation_id":"78af4405-b644-44ab-b58d-53ce4d62acc0"})).await;
    assert_eq!(acquired["t"], "browser_control", "{acquired}");
    assert_eq!(acquired["control"]["state"], "user");
    request["operation"] = json!("disable");
    exchange(&router, request).await;
    assert_eq!(recovered["t"], "browser", "{recovered}");
    assert_eq!(recovered["observation"]["state"], "live");
    assert_eq!(released["observation"]["state"], "ready");
    assert_eq!(
        observed_again["observation"]["context_id"],
        recovered["observation"]["context_id"]
    );
    assert_eq!(
        observed_again["observation"]["frame"]["data"],
        recovered["observation"]["frame"]["data"]
    );
}
