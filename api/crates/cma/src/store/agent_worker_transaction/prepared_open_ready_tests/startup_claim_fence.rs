use super::*;
use crate::store::agent_admission::mongo_integration_tests::c3b_idle_startup_fixture;
use layer2_core::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
use mongodb::{event::command::CommandEvent, event::EventHandler, options::ClientOptions, Client};
use std::{
    sync::{mpsc, Mutex},
    time::{Duration, SystemTime},
};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn startup_claim_evidence_refuses_a_superseded_fence() {
    let (client, database, store, admission) = c3b_idle_startup_fixture("claim_stale_fence").await;
    let agent = store.get_agent(&admission.agent_id).await.unwrap().unwrap();
    let candidate = ScopedCandidate {
        id: agent.id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        shard_id: layer2_core::sandbox_shard_id(agent.sandbox_id.as_str()),
        placement_revision: 1,
    };
    let agent_id = doc! {"_id": agent.id.as_str()};
    let before = store
        .agents
        .find_one(agent_id.clone())
        .await
        .unwrap()
        .unwrap();
    let lease_before = before.get_document("op_lease").unwrap();
    let fence = lease_before.get_i64("op_fence").unwrap();
    let parents = [
        (&store.sandboxes, agent.sandbox_id.as_str()),
        (&store.workspaces, agent.workspace_id.as_str()),
        (&store.worktrees, agent.worktree_id.as_str()),
    ];
    let mut parents_before = Vec::new();
    for (rows, id) in parents {
        parents_before.push(rows.find_one(doc! {"_id": id}).await.unwrap().unwrap());
    }

    let (observed, issued) = tokio::sync::oneshot::channel();
    let (resume, released) = mpsc::channel();
    let pause = Mutex::new(Some((observed, released)));
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let agents = store.agents.name().to_owned();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        let CommandEvent::Started(event) = event else {
            return;
        };
        if event.command.get_str("update").ok() != Some(agents.as_str())
            || !event.command.get_array("updates").is_ok_and(|updates| {
                updates.iter().any(|update| {
                    update
                        .as_document()
                        .and_then(|update| update.get_document("u").ok())
                        .and_then(|mutation| mutation.get_document("$inc").ok())
                        .is_some_and(|increment| {
                            increment.contains_key("agent_startup_claim_revision")
                        })
                })
            })
        {
            return;
        }
        if let Some((observed, released)) = pause.lock().unwrap().take() {
            observed.send(event.command).unwrap();
            released.recv_timeout(Duration::from_secs(15)).unwrap();
        }
    }));
    let claiming_client = Client::with_options(options).unwrap();
    let claiming_store = MongoSandboxStore::open(&claiming_client, &database)
        .await
        .unwrap();
    let claim = tokio::spawn(async move {
        let buckets = [candidate.shard_id];
        let scope = WorkScope {
            member_instance_id: "fixture-manager",
            protocol: PROTOCOL_VERSION,
            buckets: &buckets,
            placement_revision: candidate.placement_revision,
        };
        claiming_store
            .claim_in(&scope, &candidate, SystemTime::now(), None)
            .await
    });
    let command = tokio::time::timeout(Duration::from_secs(15), issued)
        .await
        .expect("startup claim did not issue its evidence write")
        .unwrap();
    let successor_expiry = mongodb::bson::DateTime::now().timestamp_millis() + 60_000;
    let successor_write = store
        .agents
        .update_one(
            agent_id.clone(),
            doc! {"$set": {
                "op_lease.op_fence": fence + 1,
                "op_lease.owner_member": "successor-manager",
                "op_lease.lease_until_ms": successor_expiry,
            }},
        )
        .await;
    resume.send(()).unwrap();
    assert_eq!(successor_write.unwrap().modified_count, 1);
    assert!(claim
        .await
        .unwrap()
        .map_err(|error| error.store_error)
        .unwrap()
        .is_none());

    assert_eq!(command.get_str("comment").unwrap(), "lifecycle.transition");
    let update = command.get_array("updates").unwrap()[0]
        .as_document()
        .unwrap();
    let query = update.get_document("q").unwrap();
    assert_eq!(query.get_i64("op_lease.op_fence").unwrap(), fence);
    let conditions = query.get_array("$and").unwrap();
    assert!(conditions.contains(&mongodb::bson::Bson::Document(doc! {"status": "starting"})));
    let admission_conditions = conditions
        .last()
        .unwrap()
        .as_document()
        .unwrap()
        .get_array("$and")
        .unwrap();
    assert_eq!(
        admission_conditions[1]
            .as_document()
            .unwrap()
            .get_document("op_lease")
            .unwrap(),
        lease_before,
    );

    let mut successor = before;
    let lease = successor.get_document_mut("op_lease").unwrap();
    lease.insert("op_fence", fence + 1);
    lease.insert("owner_member", "successor-manager");
    lease.insert("lease_until_ms", successor_expiry);
    assert_eq!(
        store.agents.find_one(agent_id).await.unwrap(),
        Some(successor)
    );
    for ((rows, id), prior) in parents.into_iter().zip(parents_before) {
        assert_eq!(rows.find_one(doc! {"_id": id}).await.unwrap(), Some(prior));
    }
    client.database(&database).drop().await.unwrap();
}
