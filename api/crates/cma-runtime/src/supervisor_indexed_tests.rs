//! Explicit test selection; production format selection is a separate boundary.
use super::*;
use crate::install::InstallIntent;
use crate::mutation_journal::Operation;
use cma_runtime_wire::agent::{AgentCloseRequest, AgentSlot, HomeFile};
use cma_runtime_wire::runtime::RuntimeCredential;
use cma_runtime_wire::wire::FencedRequest;
use cma_runtime_wire::workspace::{
    WorkspaceRequest, WorkspaceSource, WorktreeRef, WorktreeRequest,
};

#[path = "supervisor_indexed_fixture.rs"]
pub(super) mod fixture;
use crate::mutation_ledger::Ledger;
use crate::mutation_store::Store;
use fixture::*;
#[path = "supervisor_ledger_recovery_tests.rs"]
mod recovery_faults;

async fn indexed(config: &RuntimeConfig, pages: u32) -> (Arc<Supervisor>, Arc<Ledger>) {
    let mut supervisor = Supervisor::new(config.clone(), SupervisorBoundary::default()).unwrap();
    crate::fs_durability::create_dir_all(&config.state_root).unwrap();
    let directory = config.state_root.join("indexed-test");
    let create = !directory.exists();
    let ledger = Arc::new(
        Ledger::open(directory, config.clone(), create, pages)
            .await
            .unwrap(),
    );
    Arc::get_mut(&mut supervisor).unwrap().mutations =
        Store::new(config.clone(), Some(Arc::clone(&ledger)));
    if create {
        crate::install::run(
            config,
            &InstallIntent::new("install-indexed-test", Vec::new()),
        )
        .await
        .unwrap();
    }
    (supervisor, ledger)
}
async fn close_store(supervisor: Arc<Supervisor>, ledger: Arc<Ledger>) {
    drop(supervisor);
    Arc::try_unwrap(ledger)
        .ok()
        .expect("all tickets completed")
        .close()
        .await
        .unwrap();
}

#[cfg(target_os = "linux")]
#[path = "supervisor_indexed_restart_teardown_tests.rs"]
mod restart_teardown;

use crate::mutation_ledger::{
    Descendants, Mutation, MutationEntry, MutationLifetime, MutationScope,
};
use axum::http::StatusCode;
use cma_runtime_wire::wire::v4::{
    MutationRefusal, OpenAgentCompletePayload, OpenAgentCompleteResponse, OPEN_AGENT_COMPLETE_PATH,
};
use sha2::{Digest, Sha256};

fn open_mutation(
    supervisor: &Supervisor,
    origin: u64,
    request: &OpenAgentCompletePayload,
) -> Mutation {
    Mutation {
        scope: MutationScope::AgentSlot {
            workspace: WORKSPACE.into(),
            slot: SLOT.into(),
        },
        action: "open_agent_complete",
        rt_op_id: request.rt_op_id.clone(),
        originating_fence: origin,
        fingerprint: Sha256::digest(serde_json::to_vec(request).unwrap()).into(),
        descendants: Descendants::Preserve,
        lifetime: MutationLifetime::Runtime {
            boot_id: supervisor.boot_id().into(),
        },
        historical_workspace: Some(PROJECT.into()),
        historical_worktree: Some(SLOT.into()),
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn indexed_stop_recovers_in_current_boot_and_refuses_stale_boot_replay() {
    use restart_teardown::{open_agent, restart_agent, restarted, stop_agent, stopped};

    let fixture = RuntimeFixture::new();
    let (supervisor, base) = fixture.provision().await;
    let opened = open_agent(&supervisor, 1, 10, base.clone()).await;
    stopped(stop_agent(&supervisor, 2, 2, 11).await);
    let reopened = restarted(restart_agent(&supervisor, 3, 3, 12, &opened, &base).await);
    assert_eq!(
        reopened.receipt.reopened.conversation_id,
        opened.receipt.conversation_id
    );
    assert_eq!(
        restarted(restart_agent(&supervisor, 3, 3, 12, &opened, &base).await),
        reopened
    );
    let bridge = supervisor.bridge(SLOT).await.unwrap();
    assert!(!bridge.is_ended());

    let request = cma_runtime_wire::wire::v4::StopAgentPayload {
        rt_op_id: id(13),
        slot: AgentSlot::new(SLOT),
    };
    let ledger = supervisor.mutations.mutation_ledger().unwrap();
    let permit = ledger
        .admit_mutation(
            4,
            Mutation {
                scope: MutationScope::AgentSlot {
                    workspace: WORKSPACE.into(),
                    slot: SLOT.into(),
                },
                action: "stop_agent",
                rt_op_id: request.rt_op_id.clone(),
                originating_fence: 4,
                fingerprint: Sha256::digest(serde_json::to_vec(&request).unwrap()).into(),
                descendants: Descendants::Preserve,
                lifetime: MutationLifetime::Runtime {
                    boot_id: supervisor.boot_id().into(),
                },
                historical_workspace: Some(PROJECT.into()),
                historical_worktree: None,
            },
        )
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        ledger.begin_mutation(&permit).await.unwrap().unwrap(),
        MutationEntry::New
    ));
    let result = stopped(stop_agent(&supervisor, 4, 4, 13).await);
    assert_eq!(stopped(stop_agent(&supervisor, 4, 4, 13).await), result);
    assert!(bridge.is_ended());
    assert!(supervisor.bridge(SLOT).await.is_none());

    let supervisor = restart_after_ledger_release(supervisor).await;
    let wrong_boot = restart_agent(&supervisor, 4, 3, 12, &opened, &base).await;
    assert_eq!(wrong_boot.1["code"], "runtime_mutation_runtime_changed");
    let old_stop = stop_agent(&supervisor, 4, 4, 13).await;
    assert_eq!(old_stop.1["code"], "runtime_mutation_runtime_changed");
    let fresh_stop = stopped(stop_agent(&supervisor, 5, 5, 14).await);
    assert_eq!(fresh_stop.authority_fence, 5);
    assert!(supervisor.bridge(SLOT).await.is_none());
    assert!(fixture
        .config
        .agent_home(SLOT)
        .join("config.toml")
        .is_file());
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn indexed_supervisor_replays_exactly_and_checks_bridge_before_completed_open() {
    let fixture = RuntimeFixture::new();
    let (supervisor, base) = fixture.provision().await;
    let request = open_payload(10, base);
    let dispatch = |request| slot_request(&supervisor, OPEN_AGENT_COMPLETE_PATH, 1, 1, request);
    let opened: OpenAgentCompleteResponse = receipt(dispatch(request.clone()).await);
    let bridge = supervisor.bridge(SLOT).await.unwrap();
    assert_eq!(
        receipt::<OpenAgentCompleteResponse>(dispatch(request.clone()).await),
        opened
    );
    assert!(Arc::ptr_eq(
        &bridge,
        &supervisor.bridge(SLOT).await.unwrap()
    ));
    let agent_home = fixture.config.agent_home(SLOT);
    assert_eq!(
        std::fs::read(agent_home.join("spawned")).unwrap(),
        b"spawn\n"
    );
    bridge.terminate().await.unwrap();
    let dead_bridge = dispatch(request).await;
    assert_ne!(dead_bridge.0, StatusCode::OK);
    assert_eq!(dead_bridge.1["code"], "agent_process_not_live");
    let removed = purge_slot(&supervisor, 2, 2, 11).await;
    fixture.assert_slot_absent();

    let supervisor = restart_after_ledger_release(supervisor).await;
    assert_eq!(purge_slot(&supervisor, 2, 2, 11).await, removed);
    fixture.assert_slot_absent();
}

#[cfg(not(target_os = "linux"))]
#[tokio::test]
async fn indexed_live_slot_teardown_fails_closed_without_linux_process_evidence() {
    use cma_runtime_wire::wire::v4::{
        ControlRequest, PurgeAgentSlotPayload, StopAgentPayload, WorktreeTarget,
    };

    let fixture = RuntimeFixture::new();
    let (supervisor, base) = fixture.provision().await;
    let request = open_payload(10, base);
    let dispatch = |request| slot_request(&supervisor, OPEN_AGENT_COMPLETE_PATH, 1, 1, request);
    let opened: OpenAgentCompleteResponse = receipt(dispatch(request.clone()).await);
    let bridge = supervisor.bridge(SLOT).await.unwrap();
    assert_eq!(
        receipt::<OpenAgentCompleteResponse>(dispatch(request.clone()).await),
        opened
    );
    assert!(Arc::ptr_eq(
        &bridge,
        &supervisor.bridge(SLOT).await.unwrap()
    ));
    let agent_home = fixture.config.agent_home(SLOT);
    assert_eq!(
        std::fs::read(agent_home.join("spawned")).unwrap(),
        b"spawn\n"
    );

    let stop = submit(
        &supervisor,
        "/runtime/control",
        &ControlRequest::StopAgent(fenced_v4(
            &supervisor,
            2,
            2,
            Some(WORKSPACE),
            StopAgentPayload {
                rt_op_id: id(11),
                slot: AgentSlot::new(SLOT),
            },
        )),
    )
    .await;
    assert_eq!(stop.0, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(stop.1["code"], "agent_process_finality_unconfirmed");
    assert!(!bridge.is_ended());

    bridge.terminate().await.unwrap();
    let dead_bridge = slot_request(&supervisor, OPEN_AGENT_COMPLETE_PATH, 2, 1, request).await;
    assert_ne!(dead_bridge.0, StatusCode::OK);
    assert_eq!(dead_bridge.1["code"], "agent_process_not_live");

    let purge = slot_request(
        &supervisor,
        PURGE,
        3,
        3,
        PurgeAgentSlotPayload {
            rt_op_id: id(12),
            slot: AgentSlot::new(SLOT),
            worktree: Some(WorktreeTarget {
                workspace: PROJECT.into(),
                name: SLOT.into(),
            }),
        },
    )
    .await;
    assert_eq!(purge.0, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(purge.1["code"], "agent_process_finality_unconfirmed");
    assert!(agent_home.join("config.toml").is_file());
}

#[tokio::test]
async fn indexed_started_open_recreation_is_indeterminate_and_never_spawns() {
    let fixture = RuntimeFixture::new();
    let (supervisor, base) = fixture.provision().await;
    let request = open_payload(10, base);
    let ledger = supervisor.mutations.mutation_ledger().unwrap();
    let permit = ledger
        .admit_mutation(1, open_mutation(&supervisor, 1, &request))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        ledger.begin_mutation(&permit).await.unwrap().unwrap(),
        MutationEntry::New
    ));

    let supervisor = restart_after_ledger_release(supervisor).await;
    let interrupted =
        slot_request(&supervisor, OPEN_AGENT_COMPLETE_PATH, 1, 1, request.clone()).await;
    assert_ne!(interrupted.0, StatusCode::OK);
    assert_eq!(interrupted.1["code"], "runtime_mutation_runtime_changed");
    let mut changed = request;
    changed.launch.args.push("changed".into());
    let conflicting = slot_request(&supervisor, OPEN_AGENT_COMPLETE_PATH, 1, 1, changed).await;
    assert_eq!(conflicting.1["code"], "runtime_mutation_replay_mismatch");
    fixture.assert_slot_absent();
    assert!(supervisor.bridge(SLOT).await.is_none());
}

#[tokio::test]
async fn indexed_preparation_admits_after_1024_unresolved_operations() {
    use cma_runtime_wire::runtime_ledger_status::RuntimeLedgerStatus;

    let fixture = RuntimeFixture::new();
    let supervisor = fixture.start().await;
    let ledger_ref = supervisor.mutations.mutation_ledger().unwrap();
    let mutation = |rank| Mutation {
        scope: MutationScope::AgentSlot {
            workspace: "project".into(),
            slot: "agent-1".into(),
        },
        action: "prepare_agent_resources",
        rt_op_id: format!("{rank:064x}"),
        originating_fence: rank,
        fingerprint: [9; 32],
        descendants: Descendants::Preserve,
        lifetime: MutationLifetime::Runtime {
            boot_id: supervisor.boot_id().into(),
        },
        historical_workspace: Some("project".into()),
        historical_worktree: Some("agent-1".into()),
    };
    for rank in 1..=1024 {
        let permit = ledger_ref
            .admit_mutation(rank, mutation(rank))
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            ledger_ref.begin_mutation(&permit).await.unwrap().unwrap(),
            MutationEntry::New
        ));
    }
    let permit = ledger_ref
        .admit_mutation(1025, mutation(1025))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        ledger_ref.begin_mutation(&permit).await.unwrap().unwrap(),
        MutationEntry::New
    ));
    let RuntimeLedgerStatus::Indexed { counters } = ledger_ref.observation().await.unwrap() else {
        panic!("expected an indexed runtime");
    };
    assert_eq!(counters.started, 1025);
    assert_eq!(counters.terminal, 0);
    fixture.assert_slot_absent();
}

#[tokio::test]
async fn indexed_cleanup_admission_supersedes_started_create_before_resource_recovery() {
    let fixture = RuntimeFixture::new();
    let (supervisor, base) = fixture.provision().await;
    let request = open_payload(10, base);
    let ledger = supervisor.mutations.mutation_ledger().unwrap();
    let permit = ledger
        .admit_mutation(1, open_mutation(&supervisor, 1, &request))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        ledger.begin_mutation(&permit).await.unwrap().unwrap(),
        MutationEntry::New
    ));
    let purged = purge_slot(&supervisor, 2, 2, 11).await;
    assert_eq!(purged.receipt.slot.as_str(), SLOT);
    let stale = slot_request(&supervisor, OPEN_AGENT_COMPLETE_PATH, 1, 1, request).await;
    assert_eq!(stale.0, StatusCode::CONFLICT);
    assert_eq!(
        serde_json::from_value::<MutationRefusal>(stale.1).unwrap(),
        MutationRefusal::StaleFence { current_fence: 2 }
    );
    assert_eq!(
        supervisor
            .mutations
            .mutation_ledger()
            .unwrap()
            .publish_mutation(&permit, || -> Result<()> {
                panic!("purged slot attempted to publish")
            })
            .await
            .unwrap(),
        Err(MutationRefusal::StaleFence { current_fence: 2 })
    );
    fixture.assert_slot_absent();
    assert!(supervisor.bridge(SLOT).await.is_none());
}
