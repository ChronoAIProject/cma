use crate::agent_manager::shard_router::{DispatchRouting, ShardRouter};
use crate::agent_manager::AgentManager;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::sandbox::worker_tests::native_suspension_tests::{
    backend::RetirementProbePause, nonexecuting_recovery_tests::fenced_native::FencedNativeFixture,
    runtime_image,
};
use crate::sandbox::LiveAgentRegistry;
use crate::store::{agent_ownership::MongoAgentOwnership, MongoSandboxStore};
use layer2_core::agent_ownership::{Member, OwnershipCoordinator, PROTOCOL_VERSION};
use layer2_core::sandbox::store::{AgentStore, SandboxStore, WorktreeStore};
use layer2_core::sandbox::{AgentStatus, SandboxStatus};
use mongodb::bson::{doc, Document};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::time::{sleep, timeout, timeout_at, Instant};

pub(super) async fn reopen_with_renewal(peer: bool) {
    let mut fixture = FencedNativeFixture::new().await;
    let image = runtime_image();
    let created = fixture.create_with_empty_bootstrap_roster().await;
    let active = fixture
        .drive(&created.id, SandboxStatus::Active, &image)
        .await;
    let agent = fixture.prepare_agent(&active, SystemTime::now(), 1).await;
    let original_worktree = fixture
        .store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let paused = fixture.pause(&active).await;
    let parked_agent = fixture.store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(parked_agent.status, AgentStatus::Paused);
    let reviving = fixture
        .store
        .admit_provided_credential_revive_fixture(&paused, &layer2_core::now_rfc3339())
        .await;

    let database = fixture.database();
    let peer_client =
        mongodb::Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
            .await
            .unwrap();
    let remote = Arc::new(
        MongoSandboxStore::open(&peer_client, database.name())
            .await
            .unwrap(),
    );
    let (execution, observer, holder) = if peer {
        (&remote, &fixture.store, "fixture-reopen-peer")
    } else {
        (&fixture.store, &remote, "fixture-member")
    };
    let phases = observer.sandbox_phases("reviving");
    let shard = layer2_core::sandbox_shard_id(reviving.id.as_str());
    let incumbent = observer
        .read_admitted_sandbox_operation(&reviving.id, shard)
        .await
        .unwrap()
        .unwrap();
    let parent = database.collection::<Document>("sandboxes");
    let placed = if peer {
        let expired_at = phases.server_time_ms().await.unwrap() - 1;
        set_exact_expiry(&parent, &incumbent, expired_at).await;
        let expired = observer
            .read_admitted_sandbox_operation(&reviving.id, shard)
            .await
            .unwrap()
            .unwrap();
        let Confirmed::Applied(placed) = execution
            .sandbox_phases("reviving")
            .claim_expired_operation(&expired, holder, incumbent.owner_epoch + 1)
            .await
            .unwrap()
        else {
            panic!("the peer must acquire the expired numbered Revive");
        };
        assert_eq!(placed.lease.op_id, incumbent.lease.op_id);
        assert_eq!(
            placed.lease.originating_fence(),
            incumbent.lease.originating_fence()
        );
        assert_eq!(placed.lease.op_fence, incumbent.lease.op_fence + 1);
        assert_eq!(placed.owner_epoch, incumbent.owner_epoch + 1);
        placed
    } else {
        incumbent
    };
    assert_eq!(placed.lease.owner_member, holder);

    let ownership = OwnershipCoordinator::register(
        Arc::new(
            MongoAgentOwnership::open(database.client(), database.name())
                .await
                .unwrap(),
        ),
        Member {
            instance_id: holder.into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://fixture.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 8,
        },
    )
    .await
    .unwrap();
    let manager = AgentManager::for_test(
        ownership.clone(),
        execution.clone(),
        Arc::new(LiveAgentRegistry::default()),
    );
    let lifecycle = crate::agent_lifecycle::LifecycleDrain::fixture(1);
    manager.register_lifecycle(lifecycle).unwrap();
    let custody = Arc::new(execution.create_credential_custody_fixture().await);
    let original_expiry = phases.server_time_ms().await.unwrap() + 4_500;
    assert!(original_expiry < placed.lease.deadline_at_ms);
    set_exact_expiry(&parent, &placed, original_expiry).await;
    manager.activate().await.unwrap();
    let router = Arc::new(ShardRouter::new(holder.into()));
    let dispatch = DispatchRouting::new(ownership.clone(), router.clone());
    router
        .replace_membership(&ownership.subscribe_membership().borrow(), Instant::now())
        .unwrap();
    // Keep placement current while the provider is held across a membership lease.
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let coordinator = ownership.clone();
    let membership = tokio::spawn(async move {
        router
            .run_membership_updates(&coordinator, &[], None, stopped)
            .await;
    });
    let worker =
        fixture.worker_for_routing(&image, holder, execution.clone(), custody, dispatch.clone());
    worker.install_lifecycle_renewal(ownership.clone()).unwrap();
    let resume_pause = Arc::new(RetirementProbePause::default());
    *fixture.backend().resume_dispatch_pause.lock().unwrap() = Some(resume_pause.clone());
    let (reply, release_reply) = fixture.backend().pause_reopen_reply();

    let mut running =
        tokio::spawn(async move { worker.run_due_in(SystemTime::now(), &dispatch).await });
    timeout(Duration::from_secs(3), resume_pause.entered.notified())
        .await
        .unwrap();
    let lease = timeout(Duration::from_secs(5), async {
        loop {
            let active = observer
                .read_admitted_sandbox_operation(&reviving.id, shard)
                .await
                .unwrap()
                .unwrap();
            let now = phases.server_time_ms().await.unwrap();
            assert!(
                now < original_expiry,
                "renewal must commit before original expiry"
            );
            if active.lease.lease_until_ms > original_expiry {
                break active.lease;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(lease.owner_member, holder);
    assert_eq!(lease.op_fence, placed.lease.op_fence);
    assert_eq!(lease.op_id, placed.lease.op_id);
    assert_eq!(lease.deadline_at_ms, placed.lease.deadline_at_ms);
    while phases.server_time_ms().await.unwrap() < original_expiry - 500 {
        sleep(Duration::from_millis(15)).await;
    }
    resume_pause.release.notify_one();
    let opened = timeout(Duration::from_secs(1), reply)
        .await
        .unwrap()
        .unwrap();
    assert!(
        phases.server_time_ms().await.unwrap() < original_expiry,
        "the typed reopen proof must already be held before the original lease expires"
    );
    assert_eq!(opened.receiver.sandbox_id, reviving.id.as_str());
    assert_eq!(opened.receiver.generation, placed.runtime_generation);
    assert_eq!(
        observer.get_agent(&agent.id).await.unwrap(),
        Some(parked_agent)
    );
    while phases.server_time_ms().await.unwrap() <= original_expiry {
        sleep(Duration::from_millis(15)).await;
    }
    assert!(phases.server_time_ms().await.unwrap() < lease.lease_until_ms);
    let released_at = Instant::now();
    release_reply.send(()).unwrap();
    assert_eq!(
        timeout_at(released_at + Duration::from_secs(5), &mut running)
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
        1,
    );

    let resumed = observer.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(resumed.status, AgentStatus::Ready);
    assert_eq!(resumed.id, agent.id);
    assert_eq!(resumed.worktree_id, agent.worktree_id);
    assert_eq!(
        resumed.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    assert_eq!(
        observer.get_worktree(&original_worktree.id).await.unwrap(),
        Some(original_worktree)
    );
    let active = observer.get_sandbox(&reviving.id).await.unwrap().unwrap();
    assert_eq!(active.status, SandboxStatus::Active);
    assert_eq!(active.lifecycle.home, paused.lifecycle.home);
    assert_eq!(
        active.runtime.as_ref().unwrap().boot_id.as_deref(),
        Some(opened.receiver.boot_id.as_str())
    );
    assert_eq!(
        fixture
            .backend()
            .agent_receiver_calls()
            .iter()
            .filter(|call| call.as_str() == "agent-receiver:batch-reopen")
            .count(),
        1,
    );
    stop.send(true).unwrap();
    membership.await.unwrap();
    manager.drain().await.unwrap();
    fixture.finish().await;
}

async fn set_exact_expiry(
    parents: &mongodb::Collection<Document>,
    expected: &OperationContext,
    expires: i64,
) {
    assert_eq!(
        parents
            .update_one(
                doc! {
                    "_id": expected.resource_id(),
                    "owner_epoch": i64::try_from(expected.owner_epoch).unwrap(),
                    "op_lease": mongodb::bson::serialize_to_bson(&expected.lease).unwrap(),
                },
                doc! {"$set": {"op_lease.lease_until_ms": expires}},
            )
            .await
            .unwrap()
            .modified_count,
        1,
    );
}
