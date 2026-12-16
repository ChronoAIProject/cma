use super::{startup::startup_ready_proof, startup_claim_fence::scoped_claim, *};
use crate::store::{
    agent_admission::mongo_integration_tests::c3b_idle_startup_fixture,
    agent_ownership::MongoAgentOwnership,
};
use layer2_core::{
    agent_ownership::{Member, OwnershipCoordinator, PROTOCOL_VERSION, STORE_DEADLINE_MS},
    sandbox::store::AgentStartupPublication,
};
use std::time::Duration;
use tokio::time::Instant;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_permit_timeout_preserves_live_fence_for_ready() {
    const MEMBER: &str = "fixture-manager";
    let (client, database, store, admission) = c3b_idle_startup_fixture("permit_timeout").await;
    MongoAgentOwnership::prepare_schema(&client.database(&database))
        .await
        .unwrap();
    let store = store
        .enable_agent_ownership_with_admission(MEMBER.into(), true)
        .await
        .unwrap();
    let ownership = store.agent_ownership.as_ref().unwrap();
    let coordinator = OwnershipCoordinator::register(
        ownership.clone(),
        Member {
            instance_id: MEMBER.into(),
            relay_address: "http://fixture.invalid".into(),
            protocol: PROTOCOL_VERSION,
            draining: false,
            expires_at_ms: 0,
            owned_agents: 0,
            max_owned_agents: 8,
        },
    )
    .await
    .unwrap();
    let agent = store.get_agent(&admission.agent_id).await.unwrap().unwrap();
    let authority = coordinator.acquire(&agent.id).await.unwrap().unwrap();
    let claim = authority
        .run(scoped_claim(&store, &agent))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let proof = startup_ready_proof(&store, &claim).await;
    let at = layer2_core::now_rfc3339();
    let held = ownership
        .admit_member_write(
            MEMBER,
            Instant::now() + Duration::from_secs(1),
            "renew_batch",
        )
        .await
        .unwrap()
        .expect("test ownership must have member admission enabled");
    let started = Instant::now();
    let (custody, ready) = authority
        .run(async {
            tokio::join!(
                store.startup_custody(&claim, None),
                store.publish_startup_ready(&claim, &proof, &at),
            )
        })
        .await
        .expect("receiver authority must outlive the permit wait");
    assert!(started.elapsed() >= Duration::from_millis(STORE_DEADLINE_MS));
    assert_eq!(
        custody,
        Err(super::super::startup_transaction::deadline_error())
    );
    assert_eq!(
        ready,
        Err(super::super::startup_transaction::deadline_error())
    );
    let observed = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(observed.status, AgentStatus::Starting);
    assert_eq!(observed.operation_lease(), Some(&claim.lease));
    drop(held);

    authority
        .run(async {
            assert_eq!(
                store.startup_custody(&claim, None).await.unwrap(),
                Some(claim.lease.clone())
            );
            assert_eq!(
                store
                    .publish_startup_ready(&claim, &proof, &at)
                    .await
                    .unwrap(),
                AgentStartupPublication::Committed
            );
        })
        .await
        .expect("original receiver still owns startup");
    let ready = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(ready.operation_fence(), claim.lease.op_fence);
    client.database(&database).drop().await.unwrap();
}
