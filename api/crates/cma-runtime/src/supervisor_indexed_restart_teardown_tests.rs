use axum::http::StatusCode;
use cma_runtime_wire::wire::v4::{
    ControlRequest, ControlResponse, MutationRefusal, OpenAgentCompleteResponse, ReopenAgent,
    RestartAgentPayload, RestartAgentResponse, StopAgentPayload, StopAgentResponse,
    OPEN_AGENT_COMPLETE_PATH,
};

use super::*;

pub(super) async fn open_agent(
    supervisor: &Arc<Supervisor>,
    fence: u64,
    number: u64,
    base: String,
) -> OpenAgentCompleteResponse {
    receipt(
        slot_request(
            supervisor,
            OPEN_AGENT_COMPLETE_PATH,
            fence,
            fence,
            open_payload(number, base),
        )
        .await,
    )
}

pub(super) async fn stop_agent(
    supervisor: &Arc<Supervisor>,
    fence: u64,
    origin: u64,
    number: u64,
) -> (StatusCode, serde_json::Value) {
    let request = ControlRequest::StopAgent(fenced_v4(
        supervisor,
        fence,
        origin,
        Some(WORKSPACE),
        StopAgentPayload {
            rt_op_id: id(number),
            slot: AgentSlot::new(SLOT),
        },
    ));
    submit(supervisor, "/runtime/control", &request).await
}

pub(super) fn stopped(response: (StatusCode, serde_json::Value)) -> StopAgentResponse {
    let ControlResponse::StopAgent(receipt) = receipt(response) else {
        panic!("expected a strict Stop receipt");
    };
    assert_eq!(receipt.receipt.slot.as_str(), SLOT);
    assert_eq!(receipt.receipt.live_processes, 0);
    receipt
}

pub(super) async fn restart_agent(
    supervisor: &Arc<Supervisor>,
    fence: u64,
    origin: u64,
    number: u64,
    opened: &OpenAgentCompleteResponse,
    base: &str,
) -> (StatusCode, serde_json::Value) {
    let request = ControlRequest::RestartAgent(fenced_v4(
        supervisor,
        fence,
        origin,
        Some(WORKSPACE),
        RestartAgentPayload {
            rt_op_id: id(number),
            agent: ReopenAgent {
                agent_id: AgentSlot::new(SLOT),
                conversation_id: opened.receipt.conversation_id.clone(),
                cwd: opened.receipt.resources.worktree_path.clone(),
                home: opened.receipt.resources.home.clone(),
                launch: open_payload(number, base.to_owned()).launch,
            },
        },
    ));
    submit(supervisor, "/runtime/control", &request).await
}

pub(super) fn restarted(response: (StatusCode, serde_json::Value)) -> RestartAgentResponse {
    let ControlResponse::RestartAgent(receipt) = receipt(response) else {
        panic!("expected a strict Restart receipt");
    };
    receipt
}

#[tokio::test]
async fn indexed_owner_stop_refuses_stale_authority_after_successor_restart() {
    let fixture = RuntimeFixture::new();
    let (supervisor, base) = fixture.provision().await;
    let opened = open_agent(&supervisor, 1, 10, base.clone()).await;
    assert!(supervisor.bridge(SLOT).await.is_some());
    let first_stop = stopped(stop_agent(&supervisor, 2, 2, 11).await);
    assert_eq!(first_stop.authority_fence, 2);
    assert!(supervisor.bridge(SLOT).await.is_none());

    let restarted = restarted(restart_agent(&supervisor, 3, 3, 12, &opened, &base).await);
    assert_eq!(
        restarted.receipt.reopened.conversation_id,
        opened.receipt.conversation_id
    );
    let successor = supervisor.bridge(SLOT).await.unwrap();
    let old_stop = stop_agent(&supervisor, 2, 2, 11).await;
    assert_eq!(old_stop.0, StatusCode::CONFLICT);
    assert_eq!(
        serde_json::from_value::<MutationRefusal>(old_stop.1).unwrap(),
        MutationRefusal::StaleFence { current_fence: 3 }
    );
    assert!(Arc::ptr_eq(
        &successor,
        &supervisor.bridge(SLOT).await.unwrap()
    ));
    assert!(!successor.is_ended());
    assert!(fixture
        .config
        .agent_home(SLOT)
        .join("config.toml")
        .is_file());

    let terminal = stopped(stop_agent(&supervisor, 4, 4, 13).await);
    assert_eq!(stopped(stop_agent(&supervisor, 4, 4, 13).await), terminal);
    assert!(successor.is_ended());
    assert!(supervisor.bridge(SLOT).await.is_none());
}

#[tokio::test]
async fn confirmed_initial_open_purge_checks_correlation_and_replays() {
    use cma_runtime_wire::wire::v4::PurgeAgentSlotPayload;

    let fixture = RuntimeFixture::new();
    let (supervisor, base) = fixture.provision().await;
    let opened = open_agent(&supervisor, 1, 10, base).await;
    let bridge = supervisor.bridge(SLOT).await.unwrap();
    let bad = slot_request(
        &supervisor,
        PURGE,
        2,
        2,
        PurgeAgentSlotPayload {
            rt_op_id: id(11),
            slot: AgentSlot::new("wrong-slot"),
            worktree: None,
        },
    )
    .await;
    assert_eq!(bad.0, StatusCode::BAD_REQUEST);
    assert_eq!(bad.1["code"], "runtime_slot_mismatch");
    assert!(!bridge.is_ended());
    assert!(std::path::Path::new(&opened.receipt.resources.home).exists());

    let first = purge_slot(&supervisor, 2, 2, 11).await;
    assert!(bridge.is_ended());
    assert!(supervisor.bridge(SLOT).await.is_none());
    fixture.assert_slot_absent();
    assert_eq!(purge_slot(&supervisor, 2, 2, 11).await, first);

    let supervisor = restart_after_ledger_release(supervisor).await;
    assert_eq!(purge_slot(&supervisor, 2, 2, 11).await, first);
    fixture.assert_slot_absent();
    assert!(supervisor.bridge(SLOT).await.is_none());
}
