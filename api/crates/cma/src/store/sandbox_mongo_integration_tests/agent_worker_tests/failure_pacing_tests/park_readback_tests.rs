//! The reads that follow a park or confirmation commit with an unknown result.
use super::*;
use crate::store::{agent_inspection_park as park, sandboxes::read_sandbox};
use cma_core_store::agent_inspection_park::NumberedPark;
use layer2_core::agent_ownership::{OwnershipFailure, OwnershipToken, PROTOCOL_VERSION};
use layer3_adapter::owner_protocol::OwnershipPhase;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn an_unknown_commit_reads_only_its_own_park() {
    let (client, name) = database("inspection_park_readback").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let claim = claim_startup_fixture(&store, "readback").await;
    let (agent, lease) = (claim.agent, claim.lease);
    let binding = claim.sandbox.runtime.unwrap();
    let owner = OwnershipToken {
        agent_id: agent.id.clone(),
        instance_id: lease.owner_member.clone(),
        epoch: 1,
        protocol: PROTOCOL_VERSION,
    };
    let numbered = NumberedPark::new(
        &owner,
        &agent,
        &lease,
        OwnershipFailure::http(OwnershipPhase::Challenge, 404),
    )
    .unwrap()
    .unwrap();

    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let Ok(Some(id)) = store
        .core()
        .park_inspected_work(&agent, &binding, &numbered, read_sandbox, &mut session)
        .await
    else {
        panic!("the live operation is parked");
    };
    let recorded = |id: String| {
        let (core, numbered) = (store.core(), &numbered);
        async move { core.inspection_park_recorded(numbered, &id).await.unwrap() }
    };
    assert!(!recorded(id.clone()).await, "an open write is not visible");
    session.commit_transaction().await.unwrap();
    assert!(recorded(id.clone()).await);
    assert!(!recorded("another-park".into()).await);

    // Leave the row as the claim that consumed this park writes it.
    let row = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let stored = row.get_document(park::FIELD).unwrap();
    store
        .agents
        .update_one(
            doc! {"_id": agent.id.as_str()},
            doc! {"$set": {
                "agent_manager_work_epoch": 1_i64,
                format!("{}.retry_claimed", park::FIELD): true,
                park::CLAIM_PROOF: {
                    "id": &id, "binding": stored.get_document("binding").unwrap().clone(),
                },
            }},
        )
        .await
        .unwrap();
    let confirmation = store
        .core()
        .inspection_confirmation(&agent, Some(&owner), &lease, &binding)
        .await
        .unwrap()
        .expect("the consumed park still needs its confirmation");
    let confirmed = || async {
        store
            .core()
            .inspection_confirmed(&confirmation)
            .await
            .unwrap()
    };
    start_transaction(&mut session).await.unwrap();
    assert!(matches!(
        store
            .core()
            .confirm_inspected_work(&confirmation, &mut session)
            .await,
        Ok(true)
    ));
    assert!(!confirmed().await, "an open write is not visible");
    session.commit_transaction().await.unwrap();
    assert!(confirmed().await);
    store
        .agents
        .update_one(
            doc! {"_id": agent.id.as_str()},
            doc! {"$set": {format!("{}.id", park::FIELD): "another-park"}},
        )
        .await
        .unwrap();
    assert!(!confirmed().await);
    client.database(&name).drop().await.unwrap();
}
