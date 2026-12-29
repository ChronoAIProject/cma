use std::collections::BTreeMap;
use std::sync::Arc;

use cma_runtime_wire::agent::{AgentLaunch, AgentSlot};
use cma_runtime_wire::prepared_agent_status::PreparedAgentStatusRequest;
use cma_runtime_wire::wire::v4::{
    AgentProcessPlan, AgentResourcePlan, BootstrapPreparedRuntimePayload, CommandPlan,
    InitializeWorkspacePayload, OpenAgentCompletePayload, WorkspacePlan, WorktreeTarget,
};
use cma_runtime_wire::wire::{RequestFrame, ResponseFrame, WireOperation};
use cma_runtime_wire::workspace::WorkspaceSource;
use cma_runtime_wire::ConversationId;

use super::agent::receipts::{DirectoryIdentity, SlotBinding};
use super::agent::slot_v4::SlotProcess;
use super::{AgentProcess, Supervisor};
use crate::bridge::Bridge;
use crate::config::RuntimeConfig;
use crate::mutation_ledger::{Descendants, Mutation, MutationLifetime, MutationScope};
use crate::supervisor::mutation_fingerprint;
use crate::writer_fence::SupervisorBoundary;

fn op_id(n: u64) -> String {
    format!("{n:064x}")
}

fn launch_plan(session_id: &str) -> AgentProcessPlan {
    let script = format!(
        r#"
while IFS= read -r request; do
    case "$request" in
        *session/new*)
            mkdir -p "$HOME/sessions" || exit 16
            printf '%s\n' '{{"payload":{{"id":"{session_id}"}}}}' > "$HOME/sessions/retained.jsonl" || exit 17
            result='{{"sessionId":"{session_id}"}}' ;;
        *session/load*) result='{{}}' ;;
        *) result='{{"protocolVersion":1,"agentCapabilities":{{"loadSession":true}}}}' ;;
    esac
    id=$(printf '%s\n' "$request" | sed -nE 's/.*"id":[[:space:]]*("[^"]*"|[0-9]+).*/\1/p')
    printf '{{"jsonrpc":"2.0","id":%s,"result":%s}}\n' "$id" "$result"
done
"#
    );
    AgentProcessPlan {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script],
        env: BTreeMap::new(),
    }
}

#[tokio::test]
async fn prepared_agent_status_rejects_stale_bridge_after_slot_replacement() {
    let root = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("cma-prepared-replace-{}", uuid::Uuid::new_v4()));
    let transfer = root.join("transfer");
    let home_identity = "A".repeat(43);
    let mut config = RuntimeConfig::for_test(root.join("home"));
    config.home_identity = Some(home_identity.clone());
    config.checkpoint_root = transfer.join("cma-checkpoints");
    config
        .process_env
        .insert("TMPDIR".into(), transfer.to_str().unwrap().into());
    for path in [&config.home, &config.state_root, &transfer] {
        std::fs::create_dir_all(path).unwrap();
    }
    let supervisor = Supervisor::start(config.clone(), SupervisorBoundary::default())
        .await
        .unwrap();

    // 1. Complete prepared bootstrap + workspace init + open_agent_complete under open_op_1.
    let install_payload = BootstrapPreparedRuntimePayload {
        rt_op_id: op_id(1),
        install: CommandPlan {
            commands: vec![],
            timeout_seconds: 5,
            total_timeout_seconds: 10,
            output_limit_bytes: 1024,
        },
    };
    let install_mutation = Mutation {
        scope: MutationScope::Sandbox,
        action: "bootstrap_prepared_runtime",
        rt_op_id: install_payload.rt_op_id.clone(),
        originating_fence: 1,
        fingerprint: mutation_fingerprint(&install_payload).unwrap(),
        descendants: Descendants::Preserve,
        lifetime: MutationLifetime::Home,
        historical_workspace: None,
        historical_worktree: None,
    };
    supervisor
        .dispatch_mutation(
            2,
            install_mutation,
            install_payload,
            None,
            |s, p, st, pl| Box::pin(s.bootstrap_prepared_runtime_effect(p, st, pl)),
        )
        .await
        .unwrap()
        .unwrap();

    let ws_id = "ws-replace-1".to_owned();
    let ws_payload = InitializeWorkspacePayload {
        rt_op_id: op_id(2),
        workspace: WorkspacePlan {
            workspace_id: ws_id.clone(),
            name: "workspace".into(),
            source: WorkspaceSource::Init,
            clone_depth: 1,
            repository_connection_id: None,
        },
        setup: CommandPlan {
            commands: vec![],
            timeout_seconds: 5,
            total_timeout_seconds: 10,
            output_limit_bytes: 1024,
        },
    };
    let ws_mutation = Mutation {
        scope: MutationScope::Workspace {
            workspace: ws_id.clone(),
        },
        action: "initialize_workspace",
        rt_op_id: ws_payload.rt_op_id.clone(),
        originating_fence: 1,
        fingerprint: mutation_fingerprint(&ws_payload).unwrap(),
        descendants: Descendants::ActivateOnSuccess,
        lifetime: MutationLifetime::Home,
        historical_workspace: Some("workspace".into()),
        historical_worktree: None,
    };
    let initialized = loop {
        match supervisor
            .dispatch_mutation(
                3,
                ws_mutation.clone(),
                ws_payload.clone(),
                None,
                |s, p, st, pl| Box::pin(s.initialize_workspace_effect(p, st, pl)),
            )
            .await
        {
            Err(error) if error.code == "workspace_removal_writer_busy" => {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            outcome => break outcome.unwrap().unwrap(),
        }
    };

    let slot = AgentSlot::new("agent-1");
    let open_op_1 = op_id(3);
    let open_payload = OpenAgentCompletePayload {
        rt_op_id: open_op_1.clone(),
        resources: AgentResourcePlan {
            agent_id: slot.clone(),
            worktree: WorktreeTarget {
                workspace: "workspace".into(),
                name: "wt-1".into(),
            },
            base: initialized.workspace.resolved_commit.clone(),
            files: vec![],
            symlinks: vec![],
            skills: vec![],
        },
        launch: launch_plan("conv-original"),
    };
    let open_mutation = Mutation {
        scope: MutationScope::AgentSlot {
            workspace: ws_id.clone(),
            slot: slot.as_str().to_owned(),
        },
        action: "open_agent_complete",
        rt_op_id: open_op_1.clone(),
        originating_fence: 1,
        fingerprint: mutation_fingerprint(&open_payload).unwrap(),
        descendants: Descendants::Preserve,
        lifetime: MutationLifetime::Runtime {
            boot_id: supervisor.boot_id().to_owned(),
        },
        historical_workspace: Some("workspace".into()),
        historical_worktree: Some("wt-1".into()),
    };
    let opened = supervisor
        .dispatch_mutation(4, open_mutation, open_payload, None, |s, p, st, pl| {
            Box::pin(s.open_agent_complete_effect(p, st, pl))
        })
        .await
        .unwrap()
        .unwrap();

    // 2. Original live bridge is valid before replacement.
    let original_req = PreparedAgentStatusRequest {
        sandbox_id: config.sandbox_id.clone(),
        generation: config.generation,
        home_identity,
        boot_id: supervisor.boot_id().to_owned(),
        workspace_id: ws_id,
        slot: slot.clone(),
        open_rt_op_id: open_op_1.clone(),
        conversation_id: opened.conversation_id.clone(),
        authority_fence: 5,
    };
    assert!(matches!(
        supervisor
            .dispatch(RequestFrame::PreparedAgentStatus(original_req.clone()))
            .await,
        ResponseFrame::PreparedAgentStatus(reply) if reply.validate_for(&original_req).is_ok()
    ));

    let expected_worktree = config.home.join("workspace/.worktrees/wt-1");
    assert_eq!(
        std::path::Path::new(&opened.resources.worktree_path),
        expected_worktree
    );
    let binding = SlotBinding::read(&config, &slot).unwrap().unwrap();
    let other_worktree = expected_worktree.with_file_name("other-wt");
    std::fs::create_dir(&other_worktree).unwrap();
    let mut wrong_path = binding.clone();
    wrong_path.resources.as_mut().unwrap().worktree_path =
        other_worktree.to_str().unwrap().to_owned();
    wrong_path.worktree_identity = Some(
        DirectoryIdentity::inspect(&config.home, &other_worktree)
            .unwrap()
            .unwrap(),
    );
    wrong_path.write(&config).unwrap();
    let wrong_path_status = supervisor
        .dispatch(RequestFrame::PreparedAgentStatus(original_req.clone()))
        .await;
    binding.write(&config).unwrap();
    assert!(
        matches!(
            wrong_path_status,
            ResponseFrame::Failure(ref error)
                if error.operation == WireOperation::PreparedAgentStatus
                    && error.code == "agent_slot_identity_changed"
                    && !error.retryable
        ),
        "{wrong_path_status:?}"
    );
    assert!(matches!(
        supervisor
            .dispatch(RequestFrame::PreparedAgentStatus(original_req.clone()))
            .await,
        ResponseFrame::PreparedAgentStatus(reply) if reply.validate_for(&original_req).is_ok()
    ));

    let original_worktree = expected_worktree.with_file_name("original-wt-1");
    std::fs::rename(&expected_worktree, &original_worktree).unwrap();
    std::fs::create_dir(&expected_worktree).unwrap();
    let wrong_worktree = supervisor
        .dispatch(RequestFrame::PreparedAgentStatus(original_req.clone()))
        .await;
    std::fs::remove_dir(&expected_worktree).unwrap();
    std::fs::rename(&original_worktree, &expected_worktree).unwrap();
    assert!(
        matches!(
            wrong_worktree,
            ResponseFrame::Failure(ref error) if error.code == "prepared_agent_slot_invalid"
        ),
        "{wrong_worktree:?}"
    );
    assert!(matches!(
        supervisor
            .dispatch(RequestFrame::PreparedAgentStatus(original_req.clone()))
            .await,
        ResponseFrame::PreparedAgentStatus(reply) if reply.validate_for(&original_req).is_ok()
    ));

    // 3. Replace the live slot bridge with a real successor bridge published under open_op_2
    //    (even confirming the same conversation_id!) while retaining the stale previously-valid
    //    bridge handle so both bridges remain inspectable.
    let open_op_2 = op_id(4);
    let plan_2 = launch_plan("conv-original");
    let mut env_2 = plan_2.env;
    env_2.insert("HOME".into(), opened.resources.home.clone());
    let mut launch_2 = AgentLaunch {
        operation_id: open_op_2.clone(),
        request_sha256: String::new(),
        agent_id: slot.clone(),
        program: plan_2.program,
        args: plan_2.args,
        cwd: opened.resources.worktree_path.clone(),
        home: opened.resources.home.clone(),
        env: env_2.clone(),
    };
    launch_2.request_sha256 = launch_2.payload_sha256();
    let bridge_2 = Arc::new(Bridge::start(&launch_2, &env_2).unwrap());
    #[cfg(target_os = "linux")]
    let replacement = {
        let custody = match bridge_2.writer_session_identity().map(|identity| {
            crate::writer_process::slot_process_group::SlotProcessGroup::capture(identity, None)
        }) {
            Some(Ok(group)) => super::agent::slot_v4::SlotCustody::Verified(group),
            _ => super::agent::slot_v4::SlotCustody::Unconfirmed(None),
        };
        Arc::new(SlotProcess::new(
            launch_2.clone(),
            Arc::clone(&bridge_2),
            custody,
        ))
    };
    #[cfg(not(target_os = "linux"))]
    let replacement = Arc::new(SlotProcess::new(launch_2.clone(), Arc::clone(&bridge_2)));
    // Confirm the replacement process directly via SlotProcess::confirm (even with the same
    // conversation ID!) so replacement.confirmed == Some("conv-original") and published under open_op_2.
    let confirmed_2 = replacement.confirm(None).await.unwrap();
    assert_eq!(confirmed_2, ConversationId::new("conv-original"));
    assert!(replacement.confirms_conversation(&ConversationId::new("conv-original")));
    replacement.publish_operation(open_op_2);

    let stale_entry = supervisor
        .agents
        .write()
        .await
        .insert(
            slot.clone(),
            AgentProcess {
                launch: launch_2.clone(),
                bridge: Arc::clone(&bridge_2),
                slot: Some(Arc::clone(&replacement)),
                prepared_probe_fence: std::sync::atomic::AtomicU64::new(0),
            },
        )
        .expect("previous valid bridge was present");

    // 4. Stale check for open_op_1 MUST fail closed even though a live confirmed bridge exists
    //    with the same conversation_id and the stale previously-valid bridge has not exited yet!
    assert!(!stale_entry.bridge.is_ended());
    let ResponseFrame::Failure(failure) = supervisor
        .dispatch(RequestFrame::PreparedAgentStatus(original_req.clone()))
        .await
    else {
        panic!("replaced slot/bridge must not certify Ready for the prior open operation");
    };
    assert_eq!(failure.operation, WireOperation::PreparedAgentStatus);
    assert!(!failure.retryable);
    assert_eq!(failure.code, "prepared_agent_session_mismatch");

    // 5. Missing live confirmation (SlotProcess published under open_op_1 with empty confirmed
    //    while SlotBinding on disk still holds the conversation) MUST also reject cleanly.
    let mut unconfirmed_launch = launch_2.clone();
    unconfirmed_launch.operation_id = open_op_1.clone();
    #[cfg(target_os = "linux")]
    let unconfirmed_slot = {
        let custody = match bridge_2.writer_session_identity().map(|identity| {
            crate::writer_process::slot_process_group::SlotProcessGroup::capture(identity, None)
        }) {
            Some(Ok(group)) => super::agent::slot_v4::SlotCustody::Verified(group),
            _ => super::agent::slot_v4::SlotCustody::Unconfirmed(None),
        };
        Arc::new(SlotProcess::new(
            unconfirmed_launch.clone(),
            Arc::clone(&bridge_2),
            custody,
        ))
    };
    #[cfg(not(target_os = "linux"))]
    let unconfirmed_slot = Arc::new(SlotProcess::new(
        unconfirmed_launch.clone(),
        Arc::clone(&bridge_2),
    ));
    unconfirmed_slot.publish_operation(open_op_1.clone());
    assert!(!unconfirmed_slot.confirms_conversation(&ConversationId::new("conv-original")));
    supervisor.agents.write().await.insert(
        slot.clone(),
        AgentProcess {
            launch: unconfirmed_launch,
            bridge: Arc::clone(&bridge_2),
            slot: Some(unconfirmed_slot),
            prepared_probe_fence: std::sync::atomic::AtomicU64::new(0),
        },
    );
    let ResponseFrame::Failure(unconfirmed_failure) = supervisor
        .dispatch(RequestFrame::PreparedAgentStatus(original_req.clone()))
        .await
    else {
        panic!("unconfirmed live slot must not certify Ready");
    };
    assert_eq!(
        unconfirmed_failure.operation,
        WireOperation::PreparedAgentStatus
    );
    assert!(!unconfirmed_failure.retryable);
    assert_eq!(unconfirmed_failure.code, "prepared_agent_session_mismatch");

    // 6. Worktree directory drift MUST reject via DirectoryIdentity witness even with original live slot.
    supervisor
        .agents
        .write()
        .await
        .insert(slot.clone(), stale_entry);
    std::fs::remove_dir_all(&opened.resources.worktree_path).unwrap();
    let ResponseFrame::Failure(worktree_failure) = supervisor
        .dispatch(RequestFrame::PreparedAgentStatus(original_req))
        .await
    else {
        panic!("missing/replaced worktree directory must not certify Ready");
    };
    assert_eq!(
        worktree_failure.operation,
        WireOperation::PreparedAgentStatus
    );
    assert!(!worktree_failure.retryable);
    assert_eq!(worktree_failure.code, "prepared_agent_slot_invalid");

    let stale_entry = supervisor.agents.write().await.remove(&slot).unwrap();
    stale_entry.bridge.seal_slot_ingress().await;
    stale_entry.bridge.wait_reaped().await.unwrap();
    bridge_2.seal_slot_ingress().await;
    bridge_2.wait_reaped().await.unwrap();
    drop(supervisor);
    std::fs::remove_dir_all(root).unwrap();
}
