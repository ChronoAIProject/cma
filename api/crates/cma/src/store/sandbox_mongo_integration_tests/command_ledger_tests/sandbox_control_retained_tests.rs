use super::*;
use crate::sandbox::worker::fenced_timeout::Confirmed;
use crate::store::sandbox_mongo_integration_tests::sandbox_lifecycle_tests::{
    active_pause_fixture, assert_parked_cohort,
    commit_tests::{pause_context, publish_pause},
};
use layer2_core::sandbox::{lifecycle::MajorOpKind, FixedSandboxCredentialPrerequisite};

#[async_trait::async_trait]
impl SandboxControlAuthorizer for Custody {
    async fn authorize_sandbox_control(
        &self,
        access: &ResourceAccessService,
        record: &SandboxControlRecord,
    ) -> Result<Arc<SandboxControlAuthorization>, ResourceCommandAuthorizationError> {
        Ok(access
            .authorize_sandbox_control(&context("owner"), "fixture", record)
            .await?)
    }
}

pub(super) fn controls(
    store: &Arc<MongoSandboxStore>,
) -> (Arc<SandboxControlService>, Arc<SandboxControlWorker>) {
    let access = Arc::new(ResourceAccessService::new(
        store.clone(),
        Arc::new(Membership(MAX_MEMBERSHIP_AGE)),
    ));
    let service = SandboxControlService::new(store.clone(), access.clone(), Arc::new(Custody));
    let worker = SandboxControlWorker::new(
        store.clone(),
        access,
        Arc::new(Custody),
        Arc::new(FixedSandboxCredentialPrerequisite::Ready),
    );
    (service, worker)
}

pub(super) async fn open(client: &Client, name: &str) -> Arc<MongoSandboxStore> {
    let store = MongoSandboxStore::open(client, name)
        .await
        .unwrap()
        .enable_agent_ownership("retire-member".into())
        .await
        .unwrap();
    store.install_sandbox_admission_routing_fixture().unwrap();
    Arc::new(store)
}

pub(super) async fn active_home_with_worktrees(
    store: &MongoSandboxStore,
    suffix: &str,
) -> (Sandbox, Vec<Agent>) {
    use crate::store::sandbox_mongo_integration_tests::transaction_reconciliation_tests::command_fence::fixture::member;
    use layer2_core::agent_ownership::{OwnershipCoordinator, OwnershipStore};

    let (parent, agents) = active_pause_fixture(store, suffix).await;
    store
        .seed_b5_retirement_issuance(
            &parent,
            "mint_00000000-0000-4000-8000-000000000001",
            &"a".repeat(64),
        )
        .await;
    let mut workspace = ready_workspace(&parent, agents[0].workspace_id.as_str(), "project");
    for agent in &agents {
        let mut admission = agent_admission(&workspace, &agent.creation_key, agent.id.as_str());
        admission.agent_id = agent.id.clone();
        admission.worktree_id = agent.worktree_id.clone();
        let mut tree = admission.materialize(&workspace).unwrap().worktree;
        tree.status = WorktreeStatus::Ready;
        store.create_worktree(tree).await.unwrap();
        workspace.next_worktree_number += 1;
    }
    store.create_workspace(workspace).await.unwrap();
    let owners = store.agent_ownership.as_ref().unwrap();
    let coordinator = OwnershipCoordinator::register(
        owners.clone(),
        member(store.agent_manager_instance().unwrap()),
    )
    .await
    .unwrap();
    for child in &agents {
        let authority = coordinator.acquire(&child.id).await.unwrap().unwrap();
        let observed = owners.owner(&child.id).await.unwrap().unwrap();
        assert_eq!(observed.token, authority.token);
    }
    (parent, agents)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn uncontested_durable_pause_commits_receipt_lease_and_parked_agents_then_revives() {
    pause_and_revive(None).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn sandbox_quotas_zero_still_allows_parked_agents_to_pause_and_revive() {
    pause_and_revive(Some(0)).await;
}

async fn pause_and_revive(owner_limit: Option<u16>) {
    use layer2_core::platform_service::SandboxQuotaStore;
    let (client, name) = database("control_retained").await;
    let store = open(&client, &name).await;
    let (parent, agents) = active_pause_fixture(&store, "durable").await;
    if let Some(limit) = owner_limit {
        store
            .change_quota(&parent.owner, 0, Some(limit))
            .await
            .unwrap();
    }
    let owner = context(parent.owner.as_str());
    let (service, worker) = controls(&store);
    let pause = SandboxControlSubmission {
        sandbox_id: parent.id.clone(),
        command: SandboxControl::Pause,
        expected_revision: parent.revision,
        idempotency_key: "pause-retained".into(),
    };
    let record = service
        .admit(&owner, "fixture", pause.clone())
        .await
        .unwrap();
    assert!(record.queued());
    let id = &record.envelope.command_id;
    let execution = worker.run_one(id).await;
    let receipt = service.read(&owner, "fixture", id).await.unwrap();
    let pausing = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert!(
        matches!(receipt.status, SandboxControlStatus::Applied { sandbox_revision, disposition: SandboxControlDisposition::Scheduled, .. } if sandbox_revision == parent.revision + 1)
        && pausing.status == SandboxStatus::Pausing
        && pausing.in_flight_operation().is_some_and(|op| op.op_kind == MajorOpKind::PauseSandbox),
        "uncontested Pause must commit its visible receipt with the successor lease: worker={execution:?}, receipt={:?}, parent={:?}", receipt.status, pausing.status
    );
    execution.unwrap();
    let lease = pausing.in_flight_operation().unwrap();
    assert_parked_cohort(&store, &agents, lease).await;
    let ctx = pause_context(&pausing, lease.clone());
    assert_eq!(
        publish_pause(&store, &ctx, &pausing, &"a".repeat(64))
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    drop((worker, service, store));
    let replica = open(&client, &name).await;
    let (service, worker) = controls(&replica);
    assert_eq!(
        service.admit(&owner, "fixture", pause).await.unwrap(),
        receipt
    );
    worker.run_one(id).await.unwrap();
    let paused = replica.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(paused.status, SandboxStatus::Paused);
    let revive = SandboxControlSubmission {
        sandbox_id: parent.id.clone(),
        command: SandboxControl::Revive,
        expected_revision: paused.revision,
        idempotency_key: "revive-retained".into(),
    };
    let queued = service.admit(&owner, "fixture", revive).await.unwrap();
    let peer = open(&client, &name).await;
    let (_, other_worker) = controls(&peer);
    let id = &queued.envelope.command_id;
    let (first, second) = tokio::join!(worker.run_one(id), other_worker.run_one(id));
    assert!(first.is_ok() || second.is_ok(), "{first:?} {second:?}");
    assert!([first, second]
        .iter()
        .all(|result| matches!(result, Ok(()) | Err(SandboxControlError::Conflict))));
    let reviving = peer.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(reviving.status, SandboxStatus::Reviving);
    let successor = reviving.in_flight_operation().unwrap();
    assert_eq!(successor.op_fence, lease.op_fence + 1);
    assert_eq!(successor.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(reviving.lifecycle.home, paused.lifecycle.home);
    assert_eq!(reviving.revision, paused.revision + 1);
    assert!(
        matches!(service.read(&owner,"fixture",id).await.unwrap().status, SandboxControlStatus::Applied {sandbox_revision, ..} if sandbox_revision == reviving.revision)
    );
    assert_eq!(
        peer.sandbox_controls
            .count_documents(doc! {})
            .await
            .unwrap(),
        2
    );
    let events = peer.sandbox_events(&parent.id, 0, 10).await.unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(
                &event.kind,
                layer2_core::sandbox::SandboxEventKind::StatusChanged {
                    to: SandboxStatus::Reviving,
                    ..
                }
            ))
            .count(),
        1
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retained_reuse_blocks_quiescence_on_the_callers_session() {
    use cma_core_store::{sandbox_transactions::ApplyError, CoreStore};
    use layer2_core::sandbox::{store::SandboxStoreError, SandboxLifecycleBlocker};

    let (client, name) = database("control_same_session_reuse").await;
    let current = sandbox("sbx_same_session");
    let db = client.database(&name);
    db.create_collection("bridge_allocations").await.unwrap();
    let core = CoreStore::new(db.clone());
    let allocations = db.collection::<Document>("bridge_allocations");
    let mut session = client.start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    allocations
        .insert_one(doc! {
            "_id": "retained-setup",
            "record": { "placement": { "target": { "sandbox_id": current.id.as_str() } } },
            "channel_reuse": { "phase": "preparing" },
        })
        .session(&mut session)
        .await
        .unwrap();

    allocations
        .insert_one(doc! {
            "_id": "foreign-setup",
            "record": { "placement": { "target": { "sandbox_id": "sbx_foreign" } } },
            "channel_reuse": { "phase": "preparing" },
        })
        .session(&mut session)
        .await
        .unwrap();

    let mut next = current.clone();
    for status in [SandboxStatus::Pausing, SandboxStatus::Rotating] {
        next.status = status;
        assert!(matches!(
            core.require_legacy_reuse_quiescence(&current, &next, &mut session)
                .await,
            Err(ApplyError::Domain(SandboxStoreError::LifecycleBusy {
                status: SandboxStatus::Active,
                reason: SandboxLifecycleBlocker::WorkInProgress,
            }))
        ));
    }
    next.status = SandboxStatus::Active;
    core.require_legacy_reuse_quiescence(&current, &next, &mut session)
        .await
        .unwrap();

    allocations
        .update_one(
            doc! { "_id": "retained-setup" },
            doc! { "$set": { "channel_reuse.phase": "ready" } },
        )
        .session(&mut session)
        .await
        .unwrap();
    next.status = SandboxStatus::Pausing;
    core.require_legacy_reuse_quiescence(&current, &next, &mut session)
        .await
        .unwrap();

    session.abort_transaction().await.unwrap();
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn durable_pause_rejects_pending_reuse_before_parking_any_agent() {
    let (client, name) = database("control_legacy_setup").await;
    let store = open(&client, &name).await;
    let (parent, agents) = active_pause_fixture(&store, "pending").await;
    client.database(&name).collection::<Document>("bridge_allocations")
        .insert_one(doc! {"_id":"pending", "record":{"placement":{"target":{"sandbox_id":parent.id.as_str()}}}, "channel_reuse":{"phase":"preparing"}})
        .await.unwrap();
    let (service, worker) = controls(&store);
    let owner = context(parent.owner.as_str());
    let record = service
        .admit(
            &owner,
            "fixture",
            SandboxControlSubmission {
                sandbox_id: parent.id.clone(),
                command: SandboxControl::Pause,
                expected_revision: parent.revision,
                idempotency_key: "legacy-setup".into(),
            },
        )
        .await
        .unwrap();
    let execution = worker.run_one(&record.envelope.command_id).await;
    let receipt = service
        .read(&owner, "fixture", &record.envelope.command_id)
        .await
        .unwrap();
    assert!(
        matches!(
            receipt.status,
            SandboxControlStatus::Rejected {
                reason: SandboxControlFailure::NotEligible,
                ..
            }
        ),
        "pending setup must settle the command before any Agent is parked: {execution:?} {:?}",
        receipt.status
    );
    execution.unwrap();
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap().unwrap(),
        parent
    );
    assert!(store
        .sandbox_events(&parent.id, 0, 10)
        .await
        .unwrap()
        .is_empty());
    for agent in agents {
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap().as_ref(),
            Some(&agent)
        );
        assert_eq!(
            store.agent_log(&agent.id, 0, 10).await.unwrap().len() as u64,
            agent.conversation.last_seq
        );
    }
    client.database(&name).drop().await.unwrap();
}

#[path = "sandbox_control_retirement_tests.rs"]
mod retirement;
