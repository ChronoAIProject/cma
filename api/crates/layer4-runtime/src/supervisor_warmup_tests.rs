use std::sync::Arc;

use layer3_adapter::wire::v4::*;
use layer3_adapter::{AgentSlot, HomeFile, WorkspaceSource};

use crate::supervisor::restore_tests::{bootstrap, credential, post, receipt, Fixture};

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
    let route = "/runtime/control";
    let adopt = ControlRequest::PrepareAgentResources(Box::new(adopt));
    let result: ControlResponse = receipt(&supervisor, route, &adopt).await;
    let ControlResponse::PrepareAgentResources(adopted) = result else {
        panic!("expected prepared adoption receipt");
    };
    assert_eq!(adopted.receipt.resources, opened.receipt.resources);
    assert_eq!(
        adopted.receipt.conversation_id,
        opened.receipt.conversation_id
    );
    let replay: ControlResponse = receipt(&supervisor, route, &adopt).await;
    assert_eq!(replay, ControlResponse::PrepareAgentResources(adopted));
    assert!(Arc::ptr_eq(
        &bridge,
        &supervisor.bridge(slot.as_str()).await.unwrap()
    ));
    let replay: InitializeWorkspaceResponse =
        receipt(&supervisor, INITIALIZE_WORKSPACE_PATH, &initialize).await;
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

    let mut stop = fixture.request(
        &supervisor,
        6,
        StopAgentPayload {
            rt_op_id: format!("{:064x}", 105),
            slot,
        },
    );
    stop.provenance.as_mut().unwrap().workspace_id = Some("workspace-warm".into());
    let response: ControlResponse =
        receipt(&supervisor, route, &ControlRequest::StopAgent(stop)).await;
    let ControlResponse::StopAgent(stopped) = response else {
        panic!("expected process-zero receipt");
    };
    assert_eq!(stopped.receipt.live_processes, 0);
    assert!(supervisor.bridge("warm-agent").await.is_none());
}
