use layer3_adapter::wire::v4::{
    InitializeWorkspaceResponse, RemoveWorkspaceResponse, INITIALIZE_WORKSPACE_PATH,
    REMOVE_WORKSPACE_PATH,
};

use super::SupervisorBoundary;
use workspace_removal_tests::WorkspaceFixture;

#[path = "supervisor_warmup_tests.rs"]
mod warmup_tests;

#[path = "supervisor_workspace_reconciliation_tests.rs"]
mod workspace_reconciliation_tests;
#[path = "supervisor_workspace_removal_tests.rs"]
mod workspace_removal_tests;

#[tokio::test]
async fn workspace_removal_before_first_prepare_survives_restart_and_name_reuse() {
    let mut fixture =
        WorkspaceFixture::new("remove-before-prepare", SupervisorBoundary::default()).await;
    fixture.bootstrap().await;
    let initialize = fixture.initialize_request(2, 'b', "target_id", "target");
    let removal = fixture.removal(3, 'c', &[]);
    let removed: RemoveWorkspaceResponse = fixture
        .receipt(REMOVE_WORKSPACE_PATH, removal.clone())
        .await;
    assert_eq!(removed.receipt.workspace_id, "target_id");
    assert!(!fixture.config.home.join("target").exists());

    fixture.restart().await;
    let mut delayed = initialize;
    delayed["provenance"]["runtime"]["boot_id"] = fixture.supervisor().boot_id().into();
    let (status, _) = fixture
        .post(INITIALIZE_WORKSPACE_PATH, delayed.clone())
        .await;
    assert!(!status.is_success());
    assert!(!fixture.config.home.join("target").exists());

    let rotation = fixture.request(
        4,
        None,
        serde_json::json!({
            "rt_op_id": "e".repeat(64),
            "credential": {"value": "fixture-only", "custody_generation": 1}
        }),
    );
    let reply: layer3_adapter::wire::v4::ControlResponse = fixture
        .receipt(
            "/runtime/control",
            serde_json::json!({"t":"rotate_credential","d":rotation}),
        )
        .await;
    assert!(
        matches!(reply, layer3_adapter::wire::v4::ControlResponse::RotateCredential(receipt)
        if receipt.authority_fence == 4)
    );
    fixture.initialize(4, 'd', "successor_id", "target").await;
    let path = fixture.config.home.join("target");
    std::fs::write(path.join("sentinel"), b"successor").unwrap();
    let mut replay = removal;
    replay["authority_fence"] = 5.into();
    replay["provenance"]["runtime"]["boot_id"] = fixture.supervisor().boot_id().into();
    let replay: RemoveWorkspaceResponse = fixture.receipt(REMOVE_WORKSPACE_PATH, replay).await;
    assert_eq!(replay.authority_fence, 5);
    assert_eq!(replay.receipt, removed.receipt);
    let (status, _) = fixture.post(INITIALIZE_WORKSPACE_PATH, delayed).await;
    assert!(!status.is_success());
    assert_eq!(std::fs::read(path.join("sentinel")).unwrap(), b"successor");
}

#[tokio::test]
async fn workspace_removal_overrides_completed_initialize_replay() {
    let fixture =
        WorkspaceFixture::new("remove-after-prepare", SupervisorBoundary::default()).await;
    fixture.bootstrap().await;
    let initialize = fixture.initialize_request(2, 'b', "target_id", "target");
    let prepared: InitializeWorkspaceResponse = fixture
        .receipt(INITIALIZE_WORKSPACE_PATH, initialize.clone())
        .await;
    assert_eq!(prepared.receipt.workspace.workspace_id, "target_id");
    let path = fixture.config.home.join("target");
    assert!(path.is_dir());

    let removed: RemoveWorkspaceResponse = fixture
        .receipt(REMOVE_WORKSPACE_PATH, fixture.removal(3, 'c', &[]))
        .await;
    assert_eq!(removed.receipt.workspace_id, "target_id");
    assert!(!path.exists());

    let mut replay = initialize;
    replay["authority_fence"] = 4.into();
    let (status, _) = fixture.post(INITIALIZE_WORKSPACE_PATH, replay).await;
    assert!(!status.is_success());
    assert!(!path.exists());
}

#[cfg(target_os = "linux")]
mod slots {
    use crate::supervisor::Supervisor;
    use layer3_adapter::wire::v4::{
        ControlRequest, ControlResponse, OpenAgentCompleteResponse, PurgeAgentSlotPayload,
        PurgeAgentSlotResponse, StopAgentPayload, OPEN_AGENT_COMPLETE_PATH, PURGE_AGENT_SLOT_PATH,
    };
    use layer3_adapter::AgentSlot;

    const SLOT: &str = "agent-1";

    async fn refusal(response: reqwest::Response) -> serde_json::Value {
        assert!(!response.status().is_success());
        response.json().await.unwrap()
    }

    #[tokio::test]
    async fn changed_open_fingerprint_does_not_consume_the_reconnect_fence_or_replace_process() {
        let fixture = Supervisor::slot_fixture().await;
        let original = fixture.open(1, 'a', "1");
        let opened = fixture.opened().await;
        let bridge = fixture.supervisor.bridge(SLOT).await.unwrap();
        let home = fixture.supervisor.config.agent_home(SLOT);
        let process = std::fs::read(home.join("process")).unwrap();

        let mut request = original;
        request.authority_fence = 2;
        let mut changed_worktree = request.clone();
        changed_worktree.request.resources.base = opened.receipt.resources.base_commit.clone();
        let mut changed_home = request.clone();
        changed_home.request.resources.files[0].bytes = b"different".to_vec();
        let mut changed_launch = request.clone();
        changed_launch.request.launch.args.push("different".into());
        for changed in [changed_worktree, changed_home, changed_launch] {
            let error = refusal(fixture.post(OPEN_AGENT_COMPLETE_PATH, &changed).await).await;
            assert_eq!(error["code"], "runtime_mutation_replay_mismatch");
        }

        let replay: OpenAgentCompleteResponse = fixture
            .post(OPEN_AGENT_COMPLETE_PATH, &request)
            .await
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(replay.authority_fence, 2);
        assert_eq!(replay.receipt, opened.receipt);
        assert!(std::sync::Arc::ptr_eq(
            &fixture.supervisor.bridge(SLOT).await.unwrap(),
            &bridge
        ));
        assert_eq!(std::fs::read(home.join("process")).unwrap(), process);
        assert_eq!(std::fs::read(home.join("profile")).unwrap(), b"retained");
        fixture.stop(3).await;
    }

    #[tokio::test]
    async fn completed_open_requires_its_live_bridge_after_abrupt_exit() {
        let fixture = Supervisor::slot_fixture().await;
        let open = fixture.open(1, 'a', "1");
        let opened = fixture.opened().await;
        let home = fixture.supervisor.config.agent_home(SLOT);
        let writer = fixture.supervisor.bridge(SLOT).await.unwrap();
        writer.terminate().await.unwrap();

        let refused = refusal(fixture.post(OPEN_AGENT_COMPLETE_PATH, &open).await).await;
        assert_eq!(refused["code"], "agent_process_not_live");
        assert_eq!(
            std::fs::read(home.join("conversation-effects")).unwrap(),
            b"created\n"
        );
        assert!(std::path::Path::new(&opened.receipt.resources.worktree_path).is_dir());

        fixture.stop(2).await;
        let refused = refusal(fixture.post(OPEN_AGENT_COMPLETE_PATH, &open).await).await;
        assert_eq!(refused["code"], "stale_fence");
        assert_eq!(std::fs::read(home.join("profile")).unwrap(), b"retained");
    }

    #[tokio::test]
    async fn absent_slot_stop_and_purge_replay_exact_receipts() {
        let fixture = Supervisor::slot_fixture().await;
        let slot = AgentSlot::new(SLOT);
        let stop = ControlRequest::StopAgent(fixture.request(
            1,
            1,
            StopAgentPayload {
                rt_op_id: "a".repeat(64),
                slot: slot.clone(),
            },
        ));
        let first: ControlResponse = fixture
            .post("/runtime/control", &stop)
            .await
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let second: ControlResponse = fixture
            .post("/runtime/control", &stop)
            .await
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(first, second);
        assert!(matches!(first, ControlResponse::StopAgent(reply)
            if reply.authority_fence == 1 && reply.receipt.live_processes == 0
                && reply.receipt.rt_op_id == "a".repeat(64) && reply.receipt.slot == slot));

        let purge = fixture.request(
            2,
            2,
            PurgeAgentSlotPayload {
                rt_op_id: "b".repeat(64),
                slot: slot.clone(),
                worktree: None,
            },
        );
        let route = PURGE_AGENT_SLOT_PATH.replace("{slot}", SLOT);
        let original: PurgeAgentSlotResponse = fixture
            .post(&route, &purge)
            .await
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let replay: PurgeAgentSlotResponse = fixture
            .post(&route, &purge)
            .await
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(original, replay);
        assert_eq!(replay.authority_fence, 2);
        assert_eq!(replay.receipt.rt_op_id, "b".repeat(64));
        assert_eq!(replay.receipt.slot, slot);
        assert!(fixture.supervisor.bridge(SLOT).await.is_none());
        assert!(!fixture.supervisor.config.agent_home(SLOT).exists());
    }
}
