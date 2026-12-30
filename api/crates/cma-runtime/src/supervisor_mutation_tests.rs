use cma_runtime_wire::wire::v4::{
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
    let reply: cma_runtime_wire::wire::v4::ControlResponse = fixture
        .receipt(
            "/runtime/control",
            serde_json::json!({"t":"rotate_credential","d":rotation}),
        )
        .await;
    assert!(
        matches!(reply, cma_runtime_wire::wire::v4::ControlResponse::RotateCredential(receipt)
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
    use crate::test_markers::wait_for_pids;
    use cma_runtime_wire::agent::AgentSlot;
    use cma_runtime_wire::wire::v4::{
        ControlRequest, ControlResponse, OpenAgentCompleteResponse, PurgeAgentSlotPayload,
        PurgeAgentSlotResponse, StopAgentPayload, OPEN_AGENT_COMPLETE_PATH, PURGE_AGENT_SLOT_PATH,
    };
    use std::time::Duration;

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
        let process_file = home.join("process");
        let process = wait_for_pids::<1>(&process_file, Duration::from_secs(5)).await;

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
        assert_eq!(
            wait_for_pids(&process_file, Duration::from_secs(5)).await,
            process
        );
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
    #[tokio::test]
    async fn v4_slot_adoption_resumes_after_home_exchange() {
        for interruption in 0..4 {
            resume_historical_adoption(interruption).await;
        }
    }

    async fn resume_historical_adoption(interruption: u8) {
        use crate::supervisor::agent::receipts::{DirectoryIdentity, HomeAdoption, SlotBinding};
        use cma_runtime_wire::wire::v4::{CredentialPlan, PrepareAgentResourcesPayload};

        let fixture = Supervisor::slot_fixture().await;
        let opened = fixture.opened().await.receipt;
        let original_stream = fixture
            .supervisor
            .bridge(SLOT)
            .await
            .unwrap()
            .retained_output
            .stream_id();
        fixture.stop(2).await;
        let mut plan = fixture.open(3, 'c', "1").request.resources;
        plan.files[0].bytes = b"adopted".to_vec();
        let operation = "c".repeat(64);
        let slot = &plan.agent_id;
        let home = fixture.supervisor.config.agent_home(SLOT);
        let stage = crate::agent_home::staging_path(&fixture.supervisor.config, SLOT, &operation);
        std::fs::create_dir(&stage).unwrap();
        std::fs::write(stage.join("profile"), b"adopted").unwrap();
        crate::conversation::stage_retained(&home, &stage, &opened.conversation_id.0).unwrap();
        let mut binding = SlotBinding::read(&fixture.supervisor.config, slot)
            .unwrap()
            .unwrap();
        binding.home_adoption = Some(HomeAdoption {
            operation: operation.clone(),
            replacement: DirectoryIdentity::inspect(&fixture.supervisor.config.home, &stage)
                .unwrap()
                .unwrap(),
            populated: true,
            stage_attempt: 0,
            plan_digest: crate::supervisor::agent_resources::slot_home_plan(
                &operation,
                plan.clone(),
            )
            .request_sha256,
        });
        binding.write(&fixture.supervisor.config).unwrap();
        let record = home.with_file_name("slot.json");
        let mut historical = serde_json::to_value(&binding).unwrap();
        historical["home_adoption"]
            .as_object_mut()
            .unwrap()
            .remove("populated");
        std::fs::write(record, serde_json::to_vec(&historical).unwrap()).unwrap();
        if interruption > 0 {
            let temporary = stage.with_extension("exchange");
            std::fs::rename(&home, &temporary).unwrap();
            std::fs::rename(&stage, &home).unwrap();
            std::fs::rename(&temporary, &stage).unwrap();
        }
        if interruption >= 2 {
            std::fs::rename(&stage, stage.with_extension("isolated")).unwrap();
        }
        if interruption == 3 {
            std::fs::create_dir(&stage).unwrap();
            std::fs::write(stage.join("owner"), b"foreign").unwrap();
        }

        let adoption = ControlRequest::PrepareAgentResources(Box::new(fixture.request(
            3,
            3,
            PrepareAgentResourcesPayload {
                rt_op_id: operation.clone(),
                resources: plan,
                conversation_id: opened.conversation_id.clone(),
                credential: CredentialPlan {
                    value: cma_runtime_wire::runtime::RuntimeCredential::new("fixture"),
                    custody_generation: Some(1),
                    github_route: None,
                },
                launch: fixture.open(3, 'c', "1").request.launch,
            },
        )));
        let response = fixture.post("/runtime/control", &adoption).await;
        if interruption == 3 {
            assert!(!response.status().is_success());
            assert_eq!(std::fs::read(stage.join("owner")).unwrap(), b"foreign");
            assert_eq!(std::fs::read(home.join("profile")).unwrap(), b"adopted");
            assert!(fixture.supervisor.bridge(SLOT).await.is_none());
            return;
        }
        let response: ControlResponse = response.error_for_status().unwrap().json().await.unwrap();
        let ControlResponse::PrepareAgentResources(receipt) = response else {
            panic!("expected prepared-adoption receipt");
        };
        assert_eq!(receipt.receipt.rt_op_id, operation);
        assert_eq!(receipt.receipt.conversation_id, opened.conversation_id);
        assert_ne!(receipt.receipt.output_stream_id, original_stream);
        assert_eq!(
            receipt.receipt.output_stream_id,
            fixture
                .supervisor
                .bridge(SLOT)
                .await
                .unwrap()
                .retained_output
                .stream_id()
        );
        assert_eq!(std::fs::read(home.join("profile")).unwrap(), b"adopted");
        assert_eq!(
            std::fs::read(home.join("conversation-effects")).unwrap(),
            b"loaded\n"
        );
        assert!(!stage.exists());
        fixture.stop(4).await;
    }
    #[tokio::test]
    async fn v4_slot_skill_install_requires_current_home_and_preserves_foreign_stage() {
        use cma_runtime_wire::agent::{AgentSkill, SkillArchive};
        use cma_runtime_wire::agent_skill_install::AgentSkillInstallRequest;
        use cma_runtime_wire::wire::v4::InstallSkillPayload;
        use cma_runtime_wire::wire::FencedRequest;
        use sha2::{Digest, Sha256};
        use std::io::Write as _;

        let fixture = Supervisor::slot_fixture().await;
        fixture.bootstrap().await;
        let config = &fixture.supervisor.config;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("SKILL.md", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"skill fixture").unwrap();
        let bytes = zip.finish().unwrap().into_inner();
        let archive = SkillArchive {
            sha256: format!("{:x}", Sha256::digest(&bytes)),
            bytes,
        };
        crate::skills::cache_archive(config, &archive).unwrap();
        let install = AgentSkillInstallRequest::new(
            AgentSlot::new(SLOT),
            AgentSkill {
                id: "fixture-skill".into(),
                name: None,
                version: None,
                archive_sha256: archive.sha256,
                source_url: "https://example.invalid/skills/fixture".into(),
            },
        );
        let request = |fence, key: char, workspace| {
            let mut provenance = fixture.provenance(fence);
            provenance.workspace_id = Some(workspace);
            ControlRequest::InstallSkill(FencedRequest::new_v4(
                fence,
                InstallSkillPayload {
                    rt_op_id: key.to_string().repeat(64),
                    install: install.clone(),
                },
                provenance,
            ))
        };
        let workspace = fixture.provenance(1).workspace_id.unwrap();
        let home = config.agent_home(SLOT);
        assert!(!fixture
            .post("/runtime/control", &request(2, 'b', workspace.clone()))
            .await
            .status()
            .is_success());
        assert!(!home.exists());
        fixture.open_at(2).await;
        let skills = home.join("skills");
        std::fs::create_dir_all(&skills).unwrap();
        let stage = skills.join(format!(".cma-skill-{}", install.request_sha256));
        std::fs::create_dir(&stage).unwrap();
        std::fs::write(stage.join("owner"), b"preserved").unwrap();
        assert!(!fixture
            .post(
                "/runtime/control",
                &request(3, 'c', "another-workspace".into())
            )
            .await
            .status()
            .is_success());
        let target = skills.join("fixture-skill/SKILL.md");
        assert!(!target.exists());

        let old_home = home.with_file_name("owned-home");
        std::fs::rename(&home, &old_home).unwrap();
        std::fs::create_dir_all(&skills).unwrap();
        assert!(!fixture
            .post("/runtime/control", &request(4, 'd', workspace.clone()))
            .await
            .status()
            .is_success());
        assert!(!target.exists());
        std::fs::remove_dir(&skills).unwrap();
        std::fs::remove_dir(&home).unwrap();
        std::fs::rename(&old_home, &home).unwrap();

        let install_request = request(5, 'e', workspace);
        for _ in 0..2 {
            let response = fixture.post("/runtime/control", &install_request).await;
            let status = response.status();
            let body = response.bytes().await.unwrap();
            assert!(
                status.is_success(),
                "{status}: {}",
                String::from_utf8_lossy(&body)
            );
            let result: ControlResponse = serde_json::from_slice(&body).unwrap();
            assert!(matches!(result, ControlResponse::InstallSkill(reply)
                if reply.authority_fence == 5 && reply.receipt.rt_op_id == "e".repeat(64)));
        }
        assert_eq!(std::fs::read(target).unwrap(), b"skill fixture");
        assert_eq!(std::fs::read(stage.join("owner")).unwrap(), b"preserved");
        fixture.stop(6).await;
    }
}
