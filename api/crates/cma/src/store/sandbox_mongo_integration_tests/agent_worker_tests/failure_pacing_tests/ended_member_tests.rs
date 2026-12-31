//! Startup discovery after the member that holds a live claim has ended.
use super::*;
use crate::store::agent_ownership::MEMBERS;
use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
use layer2_core::sandbox::store::{AgentWorkDiscovery, AgentWorkerStore, StartupWorkFilter};
use mongodb::bson::{DateTime, Document};

async fn due(store: &MongoSandboxStore, buckets: &[u16]) -> Vec<AgentId> {
    let scope = WorkScope {
        member_instance_id: "successor",
        protocol: PROTOCOL_VERSION,
        buckets,
        placement_revision: 1,
    };
    let holds = Default::default();
    let filter = AgentWorkDiscovery::new(&holds, StartupWorkFilter::All);
    store
        .due_in(&scope, SystemTime::now(), None, 10, filter)
        .await
        .unwrap()
        .candidates
        .into_iter()
        .map(|candidate| candidate.id)
        .collect()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_live_startup_claim_is_due_early_only_after_its_member_ended() {
    let (client, name) = database("startup_ended_member").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let claim = claim_startup_fixture(&store, "ended_member").await;
    let holder = claim.lease.owner_member.clone();
    assert_ne!(holder, "successor");
    let shard = layer2_core::sandbox_shard_id(claim.sandbox.id.as_str());
    assert!(due(&store, &[shard]).await.is_empty());

    // An expired member without a named successor may still hold its claim.
    let members = client.database(&name).collection::<Document>(MEMBERS);
    members
        .insert_one(doc! {"_id": holder.as_str(), "expires_at": DateTime::from_millis(0)})
        .await
        .unwrap();
    assert!(due(&store, &[shard]).await.is_empty());

    members
        .update_one(
            doc! {"_id": holder.as_str()},
            doc! {"$set": {"terminated_by_incarnation": "successor"}},
        )
        .await
        .unwrap();
    let other = if shard == 0 { 1 } else { shard - 1 };
    assert!(due(&store, &[other]).await.is_empty());
    assert_eq!(due(&store, &[shard]).await, [claim.agent.id]);
    client.database(&name).drop().await.unwrap();
}
